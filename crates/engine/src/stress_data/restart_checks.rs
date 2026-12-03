use std::io::Write as _;
use std::path::Path;
use std::time::{Duration, Instant};

use avcode_events::{
    Command, DelegationId, DelegationOverview, DelegationWake, EngineEvent, EngineMessageSource,
    PermissionId, PermissionOutcome, RequestId, Seq, StopReason, ThreadEvent, ToolCall, ToolCallId,
    ToolCallUpdate, ToolKind, TurnId, WakeId, WakeState,
};
use avcode_storage::{DelegationLedger, DelegationWrite};
use serde::Serialize;

use super::*;

#[tokio::test]
async fn stress_restart_short() {
    exercise(8, 256).await;
}

#[tokio::test]
#[ignore = "200 interruption points with SQLite and the engine"]
async fn stress_restart_full() {
    exercise(200, 8192).await;
}

#[derive(Clone, Copy, Debug)]
enum Boundary {
    Append,
    Batch,
    Tool,
    Permission,
    Wake,
}

impl Boundary {
    const ALL: [Self; 5] = [
        Self::Append,
        Self::Batch,
        Self::Tool,
        Self::Permission,
        Self::Wake,
    ];
}

#[derive(Debug, Serialize)]
struct Restart {
    index: usize,
    boundary: String,
    committed: usize,
    recovery_scan_entries: usize,
    reopen_ms: f64,
    second_reopen_ms: f64,
    repair_entries: usize,
    ending: String,
    rows_visible_on_open: usize,
}

async fn exercise(points: usize, span: usize) {
    for (offset, boundary) in Boundary::ALL.into_iter().enumerate() {
        let mut cuts = (offset..points)
            .step_by(Boundary::ALL.len())
            .map(|index| {
                (
                    48 + events::mixed(SEED, index) as usize % (span - 48),
                    index,
                )
            })
            .collect::<Vec<_>>();
        cuts.sort_unstable();
        exercise_boundary(boundary, &cuts).await;
    }
}

async fn exercise_boundary(boundary: Boundary, cuts: &[(usize, usize)]) {
    let base = Data::new().unwrap();
    let id = Data::id(0);
    let mut store = Store::open(base.path()).unwrap();
    let connection = Connection::open(base.path()).unwrap();
    let mut prefix = stage_opening(&base, &mut store, &id, boundary);
    for &(cut, index) in cuts {
        let previous = prefix.len();
        prefix.extend((previous + 1..=cut).map(|seq| entry(seq, chunk(SEED, seq, true))));
        for batch in prefix[previous..].chunks(BATCH) {
            append(&mut store, &id, batch).unwrap();
        }
        // Every prefix has gone through the production append and committed.
        // Copy the checkpoint to preserve the same interrupted state for the
        // next point while this copy goes through recovery twice.
        let busy = connection
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap();
        assert_eq!(busy, 0);
        let data = Data::new().unwrap();
        fs::copy(base.path(), data.path()).unwrap();
        if matches!(boundary, Boundary::Batch) {
            abort_batch(&data.path(), &id, cut);
        }
        check_point(&data.path(), &id, &prefix, boundary, index).await;
    }
}

async fn check_point(
    path: &Path,
    id: &ThreadId,
    prefix: &[ThreadLogEntry],
    boundary: Boundary,
    index: usize,
) {
    let (first, visible, recovery_scan_entries) =
        reopen(path, id, matches!(boundary, Boundary::Wake)).await;
    let (second, _, second_reads) = reopen(path, id, false).await;
    assert_eq!((recovery_scan_entries, second_reads), (0, 0));
    let store = Store::open(path).unwrap();
    let saved = store.read_after(id, None).unwrap();
    assert_eq!(&saved[..prefix.len()], prefix, "point {index}");
    let repairs = &saved[prefix.len()..];
    let wording = assert_repair(repairs, boundary);
    let stats = Restart {
        index,
        boundary: format!("{boundary:?}"),
        committed: prefix.len(),
        recovery_scan_entries,
        reopen_ms: first.as_secs_f64() * 1000.,
        second_reopen_ms: second.as_secs_f64() * 1000.,
        repair_entries: repairs.len(),
        ending: wording,
        rows_visible_on_open: visible,
    };
    writeln!(
        std::io::stdout().lock(),
        "{}",
        serde_json::to_string(&stats).unwrap()
    )
    .unwrap();
}

fn abort_batch(path: &Path, id: &ThreadId, cut: usize) {
    let mut store = Store::open(path).unwrap();
    let accepted = entry(cut + 1, chunk(SEED, cut, true));
    let duplicate = entry(cut + 1, chunk(SEED, cut + 1, true));
    assert!(append(&mut store, id, &[accepted, duplicate]).is_err());
    assert_eq!(store.last_seq(id).unwrap(), Some(Seq(cut as u64)));
}

fn entry(seq: usize, event: ThreadEvent) -> ThreadLogEntry {
    ThreadLogEntry {
        seq: Seq(seq as u64),
        time_ms: CLOCK + seq as u64,
        event,
    }
}

fn stage_opening(
    data: &Data,
    store: &mut Store,
    id: &ThreadId,
    boundary: Boundary,
) -> Vec<ThreadLogEntry> {
    data.create(store, id).unwrap();
    let wake_id = WakeId("interrupted-wake".into());
    let delegations = vec![DelegationId("settled-assignment".into())];
    let first = match boundary {
        Boundary::Wake => ThreadEvent::EngineMessage {
            text: "A settled delegation returned a result.".into(),
            source: EngineMessageSource::DelegationResults {
                wake: wake_id.clone(),
                delegations: delegations.clone(),
            },
        },
        _ => ThreadEvent::UserMessage {
            text: "Inspect the generated stream.".into(),
        },
    };
    let mut prefix = vec![entry(1, first)];
    let tool = ToolCallId::new("interrupted-tool");
    match boundary {
        Boundary::Tool | Boundary::Permission => {
            prefix.push(entry(
                2,
                ThreadEvent::ToolCall(ToolCall::new(
                    tool.clone(),
                    "Read generated results",
                    ToolKind::Read,
                )),
            ));
            let mut update = ToolCallUpdate::new(tool.clone());
            update.progress = Some("Partial result".into());
            prefix.push(entry(3, ThreadEvent::ToolCallUpdate(update)));
            if matches!(boundary, Boundary::Permission) {
                prefix.push(entry(
                    4,
                    events::permission_request(PermissionId::new("waiting"), tool),
                ));
            }
        }
        Boundary::Wake => {
            let wake = DelegationWake {
                id: wake_id,
                turn: Some(TurnId(Seq::FIRST)),
                cohort: TurnId(Seq::FIRST),
                delegations,
                state: WakeState::Dispatched,
                ..DelegationWake::default()
            };
            prefix.push(entry(2, ThreadEvent::DelegationWakeChanged(wake.clone())));
            store
                .write_delegation(
                    id,
                    &prefix,
                    &DelegationWrite {
                        ledger: DelegationLedger {
                            wakes: vec![wake],
                            ..DelegationLedger::default()
                        },
                        overview: DelegationOverview::default(),
                        child: None,
                    },
                )
                .unwrap();
        }
        _ => {}
    }
    if !matches!(boundary, Boundary::Wake) {
        append(store, id, &prefix).unwrap();
    }
    prefix
}

async fn reopen(path: &Path, id: &ThreadId, check_wake: bool) -> (Duration, usize, usize) {
    let read = avcode_storage::read_counts::CountReads::start(path);
    let started = Instant::now();
    let (mut engine, mut events) =
        crate::start(crate::EngineConfig::default().database_path(path)).unwrap();
    engine
        .send(Command::ListThreads {
            request: RequestId(11),
            include_archived: true,
        })
        .unwrap();
    let summary_seen = receive(&mut events, |event| match event {
        EngineEvent::ThreadList {
            request: RequestId(11),
            threads,
        } => threads.into_iter().find(|row| &row.info.id == id),
        _ => None,
    })
    .await;
    assert_eq!(
        summary_seen.last_turn_end.unwrap().reason,
        StopReason::Interrupted
    );
    assert!(summary_seen.pending_permissions.is_empty());
    let ready = started.elapsed();
    let scanned = read.take().rows;
    engine
        .send(Command::ReplayThread {
            thread: id.clone(),
            page: Some(avcode_events::ReplayPage {
                before: None,
                forward: false,
                limit: 128,
            }),
            after: None,
            request: Some(RequestId(12)),
        })
        .unwrap();
    let page = receive(&mut events, |event| match event {
        EngineEvent::ThreadReplayPage {
            request: Some(RequestId(12)),
            page,
            ..
        } => Some(page),
        _ => None,
    })
    .await;
    assert!(page.entries.iter().any(|entry| matches!(
        entry.event,
        ThreadEvent::TurnEnd {
            reason: StopReason::Interrupted,
            ..
        }
    )));
    if check_wake {
        assert!(page.entries.iter().any(|entry| matches!(
            &entry.event,
            ThreadEvent::DelegationWakeChanged(wake) if wake.state == WakeState::Unconfirmed
        )));
    }
    engine.shutdown();
    (ready, page.entries.len(), scanned)
}

async fn receive<T>(
    events: &mut crate::EngineEvents,
    accept: impl Fn(EngineEvent) -> Option<T>,
) -> T {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(value) = accept(events.recv().await.unwrap()) {
                return value;
            }
        }
    })
    .await
    .unwrap()
}

fn assert_repair(repairs: &[ThreadLogEntry], boundary: Boundary) -> String {
    assert_eq!(
        repairs
            .iter()
            .filter(|entry| matches!(entry.event, ThreadEvent::TurnEnd { .. }))
            .count(),
        1
    );
    assert!(
        !repairs
            .iter()
            .any(|entry| matches!(entry.event, ThreadEvent::EngineMessage { .. }))
    );
    if matches!(boundary, Boundary::Permission) {
        assert!(repairs.iter().any(|entry| matches!(&entry.event,
            ThreadEvent::PermissionResolved { id, outcome: PermissionOutcome::Cancelled, .. }
                if id.0 == "waiting"
        )));
    }
    if matches!(boundary, Boundary::Wake) {
        assert!(repairs.iter().any(|entry| matches!(&entry.event,
            ThreadEvent::DelegationWakeChanged(wake) if wake.state == WakeState::Unconfirmed
        )));
    }
    repairs
        .iter()
        .find_map(|entry| match &entry.event {
            ThreadEvent::TurnEnd { detail, .. } => detail.clone(),
            _ => None,
        })
        .unwrap()
}
