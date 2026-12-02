use avcode_events::{Command, EngineEvent, ModelChoice, RequestId, Seq, ThreadLogEntry};
use avcode_storage::read_counts::CountReads;
use std::time::{Duration, Instant};

use super::*;

#[tokio::test]
async fn ready_threads_do_not_read_log_bodies_for_control() {
    let (restart, reopen) = measure(512).await;
    assert_eq!((restart, reopen), (0, 0));
}

#[tokio::test]
#[ignore = "durable append, restart and reopen measurements on long generated threads"]
async fn measure_control_reads() {
    for len in [5_000, 50_000, 250_000] {
        measure(len).await;
    }
}

#[expect(clippy::print_stdout, reason = "prints the measured reads and times")]
async fn measure(len: usize) -> (usize, usize) {
    let data = Data::new().unwrap();
    let path = data.path();
    let mut store = Store::open(&path).unwrap();
    let id = Data::id(0);
    data.create(&mut store, &id).unwrap();
    let mut entries = (1..=len).map(|n| ThreadLogEntry {
        seq: Seq(n as u64),
        time_ms: CLOCK + n as u64,
        event: if n == 1 {
            ThreadEvent::UserMessage {
                text: "Read the generated data.".into(),
            }
        } else {
            chunk(SEED, n, true)
        },
    });
    let mut times = Vec::new();
    loop {
        let batch: Vec<_> = entries.by_ref().take(BATCH).collect();
        if batch.is_empty() {
            break;
        }
        let started = Instant::now();
        append(&mut store, &id, &batch).unwrap();
        times.push(started.elapsed().as_secs_f64() * 1000.);
    }
    drop(store);
    times.sort_by(f64::total_cmp);
    let counts = CountReads::start(&path);
    let started = Instant::now();
    let (mut engine, mut events) = crate::start(
        crate::EngineConfig::default()
            .database_path(&path)
            .script(SCRIPT, Default::default()),
    )
    .unwrap();
    let restart_ms = started.elapsed().as_secs_f64() * 1000.;
    let restart = counts.take();
    let started = Instant::now();
    engine
        .send(Command::SetModelChoice {
            thread: id,
            choice: ModelChoice::default(),
            request: Some(RequestId(29)),
        })
        .unwrap();
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            match events.recv().await.unwrap() {
                EngineEvent::ModelChoiceAccepted {
                    request: RequestId(29),
                    ..
                } => break,
                EngineEvent::CommandRejected {
                    request: Some(RequestId(29)),
                    reason,
                    ..
                } => {
                    panic!("model choice was rejected: {reason}")
                }
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    let reopen_ms = started.elapsed().as_secs_f64() * 1000.;
    let reopen = counts.take();
    engine.shutdown();
    println!(
        "{len} entries, append p50 {:.3} ms p95 {:.3} ms, restart {restart_ms:.3} ms {restart:?}, reopen {reopen_ms:.3} ms {reopen:?}, database {} bytes",
        times[times.len() / 2],
        times[(times.len() - 1) * 95 / 100],
        fs::metadata(path).unwrap().len()
    );
    (restart.rows, reopen.rows)
}

/// A turn that grants in the thread, waits on a mode and reuses a native id across a reset.
fn scope_changes() -> Vec<ThreadEvent> {
    use avcode_events::{
        NativeSubagentItem, NativeTimelineGapReason, PermissionId, PermissionMode,
        PermissionOption, PermissionOptionId, PermissionOptionKind, PermissionOutcome,
        PermissionResolver, ToolCallId,
    };

    let mut request =
        events::permission_request(PermissionId::new("selected"), ToolCallId::new("tool"));
    let opt = PermissionOptionId::new("grant");
    if let ThreadEvent::PermissionRequest { options, grant, .. } = &mut request {
        *grant = Some("exact grant".into());
        options.push(PermissionOption {
            id: opt.clone(),
            label: "Allow in thread".into(),
            kind: PermissionOptionKind::AllowAlways,
        });
    }
    vec![
        ThreadEvent::UserMessage {
            text: "Begin another turn".into(),
        },
        request,
        ThreadEvent::PermissionResolved {
            id: PermissionId::new("selected"),
            outcome: PermissionOutcome::Selected { option: opt },
            by: PermissionResolver::Person,
        },
        ThreadEvent::PermissionModeWaiting {
            requested: PermissionMode::AcceptEdits,
        },
        ThreadEvent::NativeSubagentEntry {
            id: "reused".into(),
            owning_turn_start: None,
            item: NativeSubagentItem::MessageChunk {
                text: "before reset".into(),
            },
        },
        ThreadEvent::NativeTimelineGap {
            id: "reused".into(),
            reason: NativeTimelineGapReason::OutputLimit,
        },
        ThreadEvent::HarnessSessionReset,
        ThreadEvent::NativeSubagentEntry {
            id: "reused".into(),
            owning_turn_start: Some(Seq(7)),
            item: NativeSubagentItem::MessageChunk {
                text: "after reset".into(),
            },
        },
    ]
}

#[test]
fn keyed_facts_match_the_full_read_through_scope_changes() {
    use crate::permissions::grants::ThreadGrants;
    use crate::thread_log::recording::native::Ownership;
    use crate::thread_mode::{from_log, waiting_from_log};

    let data = Data::new().unwrap();
    let mut store = Store::open(data.path()).unwrap();
    let id = Data::id(0);
    data.create(&mut store, &id).unwrap();
    let memory = &mut avcode_storage::MemoryControl::default();
    let mut entries: Vec<_> = Session {
        len: 5_000,
        seed: SEED,
        tool_originals: false,
    }
    .entries()
    .collect();
    let start = entries.len();
    entries.extend(
        scope_changes()
            .into_iter()
            .enumerate()
            .map(|(offset, event)| ThreadLogEntry {
                seq: Seq((start + offset + 1) as u64),
                time_ms: CLOCK + (start + offset) as u64,
                event,
            }),
    );
    for (earlier, batch) in entries[..start]
        .chunks(BATCH)
        .chain(entries[start..].chunks(1))
        .scan(0, |earlier, batch| {
            *earlier += batch.len();
            Some((*earlier, batch))
        })
    {
        append(&mut store, &id, batch).unwrap();
        for entry in batch {
            memory.observe(entry);
        }
        let prefix = &entries[..earlier];
        let saved = store.control_summary(&id).unwrap().unwrap();
        assert_eq!(saved.last, prefix.last().map(|entry| entry.seq));
        assert_eq!(saved.logged_mode, from_log(prefix));
        assert_eq!(saved.waiting_mode, waiting_from_log(prefix));
        let grants = ThreadGrants::from_log(prefix);
        for value in ["exact grant", "EXACT GRANT", "exact grant "] {
            let expected = grants.contains(Some(value));
            assert_eq!(store.has_thread_grant(&id, value).unwrap(), expected);
            assert_eq!(memory.has_grant(value), expected);
        }
        let owners = Ownership::from_log(prefix);
        for native in ["native-0", "native-5", "reused"] {
            let expected = owners.owner(native);
            assert_eq!(
                store
                    .native_owner(&id, saved.session_scope, native)
                    .unwrap(),
                expected
            );
            assert_eq!(memory.owner(saved.session_scope, native), expected);
        }
    }
}

#[test]
#[ignore = "reads a caller-supplied prepared store from a private copy"]
#[expect(
    clippy::print_stdout,
    reason = "prints the prepared store's measurements"
)]
fn measure_prepared_controls() {
    use crate::permissions::grants::ThreadGrants;
    use crate::thread_log::recording::native::Ownership;
    use crate::thread_mode::{from_log, waiting_from_log};
    use std::collections::HashSet;

    let original = std::env::var_os("AVCODE_ADR0017_PREPARED").unwrap();
    let data = Data::new().unwrap();
    let path = data.path();
    fs::copy(original, &path).unwrap();
    let before = fs::metadata(&path).unwrap().len();
    let mut store = Store::open(&path).unwrap();
    let rows = store.list_threads().unwrap();
    let meter = CountReads::start(&path);
    let mut max = (0, 0, 0.0_f64);
    let mut elapsed = 0.0_f64;
    let mut versions = 0;
    for record in &rows {
        let id = &record.info.id;
        let started = Instant::now();
        let facts = store.prepare_control(id).unwrap();
        let ms = started.elapsed().as_secs_f64() * 1000.;
        let read = meter.take();
        max.0 = max.0.max(read.rows);
        max.1 = max.1.max(read.peak_json_bytes);
        max.2 = max.2.max(ms);
        elapsed += ms;
        versions += read.rows;
        let entries = store.read_after(id, None).unwrap();
        meter.take();
        assert_eq!(facts.logged_mode, from_log(&entries));
        assert_eq!(facts.waiting_mode, waiting_from_log(&entries));
        assert_eq!(facts.last, entries.last().map(|entry| entry.seq));
        let grants = ThreadGrants::from_log(&entries);
        let ownership = Ownership::from_log(&entries);
        let mut checked = HashSet::new();
        for entry in &entries {
            match &entry.event {
                ThreadEvent::PermissionRequest {
                    grant: Some(grant), ..
                } => {
                    assert_eq!(
                        store.has_thread_grant(id, grant).unwrap(),
                        grants.contains(Some(grant))
                    );
                }
                ThreadEvent::NativeSubagentEntry { id: scope, .. }
                | ThreadEvent::Subagent { id: scope, .. }
                | ThreadEvent::NativeTimelineGap { id: scope, .. }
                    if checked.insert(scope) =>
                {
                    assert_eq!(
                        store.native_owner(id, facts.session_scope, scope).unwrap(),
                        ownership.owner(scope)
                    );
                }
                _ => {}
            }
        }
    }
    let raw = Connection::open(&path).unwrap();
    raw.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
        row.get::<_, i64>(0)
    })
    .unwrap();
    let after = fs::metadata(&path).unwrap().len();
    println!(
        "prepared threads {}, rows {}, peak thread rows {}, peak row JSON {}, preparation total {:.3} ms max {:.3} ms, database bytes {before} -> {after}",
        rows.len(),
        versions,
        max.0,
        max.1,
        elapsed,
        max.2
    );
}

#[test]
#[ignore = "paired durable append and footprint on the mixed stress workload"]
#[expect(clippy::print_stdout, reason = "prints the paired append measurements")]
fn measure_mixed_control_writes() {
    for len in [50_000, 250_000] {
        let mut before = measure_mixed_store(len, true);
        let mut after = measure_mixed_store(len, false);
        before.1.sort_by(f64::total_cmp);
        after.1.sort_by(f64::total_cmp);
        let index = (before.1.len() - 1) * 95 / 100;
        let middle = before.1.len() / 2;
        println!(
            "mixed {len} entries, database {} -> {} bytes, append p50 {:.3} -> {:.3} ms, p95 {:.3} -> {:.3} ms",
            before.0, after.0, before.1[middle], after.1[middle], before.1[index], after.1[index]
        );
    }
}

#[expect(clippy::print_stdout, reason = "prints the preparation measurements")]
fn measure_mixed_store(len: usize, legacy: bool) -> (u64, Vec<f64>) {
    let data = Data::new().unwrap();
    let path = data.path();
    let mut store = Store::open(&path).unwrap();
    let id = Data::id(0);
    data.create(&mut store, &id).unwrap();
    let raw = Connection::open(&path).unwrap();
    if legacy {
        raw.execute("UPDATE threads SET control_version = 0", [])
            .unwrap();
    }
    let mut entries = Session {
        len,
        seed: SEED,
        tool_originals: false,
    }
    .entries();
    let mut times = Vec::new();
    loop {
        let batch: Vec<_> = entries.by_ref().take(BATCH).collect();
        if batch.is_empty() {
            break;
        }
        let started = Instant::now();
        append(&mut store, &id, &batch).unwrap();
        times.push(started.elapsed().as_secs_f64() * 1000.);
    }
    raw.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
        row.get::<_, i64>(0)
    })
    .unwrap();
    let bytes = fs::metadata(&path).unwrap().len();
    if legacy {
        let read = CountReads::start(&path);
        let started = Instant::now();
        store.prepare_control(&id).unwrap();
        let elapsed = started.elapsed().as_secs_f64() * 1000.;
        let prep = read.take();
        store.prepare_control(&id).unwrap();
        let ready = read.take();
        assert_eq!(prep.rows, len);
        assert_eq!(ready.rows, 0);
        println!(
            "mixed {len} first preparation {elapsed:.3} ms {prep:?}, ready second preparation {ready:?}"
        );
    }
    (bytes, times)
}

#[tokio::test]
async fn idle_restart_needs_no_log_entries_and_keeps_the_repair_order() {
    use avcode_events::{
        QuestionId, QuestionOutcome, StopReason, ToolCall, ToolCallId, ToolKind, ToolStatus,
    };

    let tool = ToolCallId::new("idle-tool");
    let question = QuestionId("async-q-idle".into());
    for legacy in [true, false] {
        let data = Data::new().unwrap();
        let path = data.path();
        let mut store = Store::open(&path).unwrap();
        let id = Data::id(0);
        data.create(&mut store, &id).unwrap();
        if legacy {
            Connection::open(&path)
                .unwrap()
                .execute("UPDATE threads SET control_version = 0", [])
                .unwrap();
        }
        let mut command = ToolCall::new(tool.clone(), "Background task", ToolKind::Execute);
        command.status = ToolStatus::Background;
        let entries: Vec<_> = [
            ThreadEvent::UserMessage {
                text: "Begin".into(),
            },
            ThreadEvent::ToolCall(command),
            ThreadEvent::TurnEnd {
                reason: StopReason::Completed,
                detail: None,
                failure: None,
                stop_origin: None,
            },
            ThreadEvent::QuestionRequested {
                id: question.clone(),
                question: Default::default(),
            },
        ]
        .into_iter()
        .enumerate()
        .map(|(index, event)| ThreadLogEntry {
            seq: Seq(index as u64 + 1),
            time_ms: CLOCK + index as u64,
            event,
        })
        .collect();
        append(&mut store, &id, &entries).unwrap();
        drop(store);
        let reads = CountReads::start(&path);
        let (mut engine, _) =
            crate::start(crate::EngineConfig::default().database_path(&path)).unwrap();
        let counts = reads.take();
        assert_eq!(counts.rows, 0);
        assert_eq!(counts.peak_json_bytes, 0);
        engine.shutdown();
        let repairs = Store::open_read_only(&path)
            .unwrap()
            .read_after(&id, Some(Seq(4)))
            .unwrap();
        assert!(matches!(
            &repairs[..],
            [
                ThreadLogEntry { event: ThreadEvent::QuestionResolved { id, outcome: QuestionOutcome::Interrupted }, .. },
                ThreadLogEntry { event: ThreadEvent::ToolCallUpdate(update), .. }
            ] if id == &question && update.id == tool && update.status == Some(ToolStatus::Unresolved)
        ));
    }
}
