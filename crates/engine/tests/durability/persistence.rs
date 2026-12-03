use avcode_events::{
    PermissionModeCause, RejectionKind, ReplayGap, ReplayPage, ThreadActivity, ThreadLogPage,
    ToolCall, ToolCallContent, ToolKind,
};
use avcode_storage::{Store, ThreadProjection, ThreadRecord};
use rusqlite::Connection;

use super::*;

#[path = "retained_output.rs"]
mod retained_output;

#[path = "persistence/opening.rs"]
mod opening;
#[path = "persistence/oversized_native.rs"]
mod oversized_native;
#[path = "persistence/projection_rows.rs"]
mod projection_rows;
#[path = "persistence/terminal_recovery.rs"]
mod terminal_recovery;

fn seed_thread(store: &mut Store, name: &str) -> ThreadId {
    let record = new_record(name);
    store.create_thread(&record).unwrap();
    record.info.id
}

fn new_record(name: &str) -> ThreadRecord {
    ThreadRecord {
        info: avcode_events::ThreadInfo {
            id: ThreadId::new(name),
            parent: None,
            driver: DriverSpec::Scripted {
                script: "reply".into(),
            },
        },
        harness_session_id: None,
        title: avcode_storage::UNTITLED.into(),
        model: None,
        working_directory: None,
        permission_mode: PermissionMode::Ask,
        created_at_ms: 1,
        updated_at_ms: 1,
        projection: ThreadProjection::default(),
    }
}

async fn history_page(
    engine: &Engine,
    events: &mut EngineEvents,
    thread: &ThreadId,
    before: Option<Seq>,
    limit: u32,
) -> ThreadLogPage {
    let _ = engine.send(Command::ReplayThread {
        thread: thread.clone(),
        after: None,
        request: Some(RequestId(7)),
        page: Some(ReplayPage {
            before,
            limit,
            forward: false,
        }),
    });
    let EngineEvent::ThreadReplayPage {
        thread: found,
        request: Some(RequestId(7)),
        page,
    } = next(events).await
    else {
        panic!("expected a page of the thread log");
    };
    assert_eq!(&found, thread);
    page
}

#[tokio::test]
async fn reads_a_large_saved_turn_in_bounded_pages() {
    const LAST: u64 = 100_002;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let mut store = Store::open(&path).unwrap();
    let id = seed_thread(&mut store, "long");
    let other = seed_thread(&mut store, "other");
    let third = seed_thread(&mut store, "third");
    let open = ThreadLogEntry {
        seq: Seq(1),
        time_ms: 2,
        event: ThreadEvent::UserMessage {
            text: "Long turn".into(),
        },
    };
    store
        .append_batch(&[(&id, &open), (&other, &open), (&third, &open)])
        .unwrap();
    // Bulk seed the middle as a fixture. The storage measurement separately
    // covers fsync and the public append path for the same number of entries.
    Connection::open(&path)
        .unwrap()
        .execute(
            "WITH RECURSIVE seqs(n) AS (VALUES(2) UNION ALL SELECT n+1 FROM seqs WHERE n < ?1)
         INSERT INTO thread_log (thread_id, seq, time_ms, event_json)
         SELECT id, n, n, '{\"type\":\"message_chunk\",\"text\":\"x\"}' FROM threads CROSS JOIN seqs",
            [(LAST - 1) as i64],
        )
        .unwrap();
    let end = ThreadLogEntry {
        seq: Seq(LAST),
        time_ms: LAST,
        event: ThreadEvent::TurnEnd {
            failure: None,
            stop_origin: None,
            reason: StopReason::Completed,
            detail: None,
        },
    };
    store
        .append_batch(&[(&id, &end), (&other, &end), (&third, &end)])
        .unwrap();
    drop(store);

    let (engine, mut events) = start(config(&path)).unwrap();
    let first = history_page(&engine, &mut events, &id, None, 20).await;
    assert_eq!(first.entries.len(), 20);
    assert_eq!(first.entries.last().unwrap().seq, Seq(LAST));
    assert_eq!(first.turn_started_before, Some(Seq(1)));
    assert_eq!(first.turn_open_after, None);
    assert!(first.gaps.is_empty());
    let other_page = history_page(&engine, &mut events, &other, None, 2).await;
    assert_eq!(other_page.entries.len(), 2);
    assert_eq!(other_page.entries.last().unwrap().seq, Seq(LAST));

    let second = history_page(&engine, &mut events, &id, first.older_before, u32::MAX).await;
    assert_eq!(
        second.entries.len(),
        avcode_storage::MAX_REPLAY_ENTRIES as usize
    );
    assert_eq!(
        second.entries.last().unwrap().seq.next(),
        first.entries[0].seq
    );
    assert_eq!(second.turn_open_after, Some(Seq(1)));
    assert!(second.gaps.is_empty());
    let oldest = history_page(&engine, &mut events, &id, Some(Seq(3)), 20).await;
    assert_eq!(
        oldest
            .entries
            .iter()
            .map(|entry| entry.seq)
            .collect::<Vec<_>>(),
        [Seq(1), Seq(2)]
    );
    assert_eq!(oldest.older_before, None);
    assert_eq!(oldest.turn_started_before, None);
}

#[tokio::test]
async fn replay_preserves_corrupt_rows_and_reports_bounded_sequence_gaps() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let mut store = Store::open(&path).unwrap();
    let corrupt = seed_thread(&mut store, "corrupt");
    let missing = seed_thread(&mut store, "missing");
    drop(store);
    let raw = Connection::open(&path).unwrap();
    raw.execute_batch(
        "PRAGMA ignore_check_constraints=ON;
         INSERT INTO thread_log (thread_id, seq, time_ms, event_json) VALUES
           ('corrupt',1,1,'{\"type\":\"message_chunk\",\"text\":\"before\"}'),
           ('corrupt',2,2,'{malformed'),
           ('corrupt',3,3,'{\"type\":\"unrecognized\",\"value\":9}'),
           ('corrupt',4,4,'{\"type\":\"message_chunk\",\"text\":\"after\"}'),
           ('missing',1000000,1,'{\"type\":\"message_chunk\",\"text\":\"after a hole\"}');",
    )
    .unwrap();

    let (engine, mut events) = start(config(&path)).unwrap();
    let _ = engine.send(Command::ReplayThread {
        thread: missing.clone(),
        after: None,
        request: Some(RequestId(99)),
        page: None,
    });
    assert!(matches!(
        next(&mut events).await,
        EngineEvent::CommandRejected {
            kind: RejectionKind::ReplayGap,
            request: Some(RequestId(99)),
            ..
        }
    ));
    let page = history_page(&engine, &mut events, &missing, None, 1).await;
    assert_eq!(page.entries[0].seq, Seq(1_000_000));
    assert_eq!(
        page.gaps,
        [ReplayGap {
            first: Seq(1),
            last: Seq(999_999)
        }]
    );
    assert!(page.older_before.is_none());

    let entries = replay(&engine, &mut events, &corrupt, None).await;
    assert_eq!(entries.len(), 4);
    assert_eq!(entries[1].seq, Seq(2));
    assert_eq!(entries[1].time_ms, 2);
    assert_eq!(entries[1].event, ThreadEvent::LogEntryUnreadable);
    assert_eq!(entries[2].event, ThreadEvent::Unknown);
    assert!(matches!(&entries[3].event, ThreadEvent::MessageChunk { text } if text == "after"));
    let original: String = raw
        .query_row(
            "SELECT event_json FROM thread_log WHERE thread_id='corrupt' AND seq=2",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(original, "{malformed");
}

#[tokio::test]
async fn tool_content_budget_applies_before_live_publication_and_replay() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let output = "🦀".repeat(20_000);
    let mut call = ToolCall::new(ToolCallId::new("large"), "Edit", ToolKind::Edit);
    let content = vec![
        ToolCallContent::Diff(avcode_events::Diff {
            operation: None,
            unified_patch: None,
            path: "file.rs".into(),
            old_text: Some(output.clone()),
            new_text: output.clone(),
        }),
        ToolCallContent::BinaryDiff {
            path: "asset.png".into(),
            operation: None,
            old_size_bytes: Some(31),
            new_size_bytes: Some(47),
        },
    ];
    call.status = avcode_events::ToolStatus::Failed;
    call.content.clone_from(&content);
    call.raw_output = Some(output);
    let (engine, mut events) = start(config(&path).script(
        "large",
        Script::new().emit(Duration::ZERO, ThreadEvent::ToolCall(call)),
    ))
    .unwrap();
    let (id, initial) = create(&engine, &mut events, 1, "large", None).await;
    prompt(&engine, &id, "Edit this file");
    let mut live = vec![initial];
    live.extend(turn(&mut events, &id).await);
    let bounded = live
        .iter()
        .find_map(|entry| match &entry.event {
            ThreadEvent::ToolCall(call) => Some(call),
            _ => None,
        })
        .unwrap();
    assert_eq!(bounded.id, ToolCallId::new("large"));
    assert_eq!(bounded.status, avcode_events::ToolStatus::Failed);
    let original_payload = serde_json::to_value(&bounded.content[0]).unwrap();
    assert_eq!(
        original_payload["omitted_bytes"].as_u64(),
        Some(original_payload["original_bytes"].as_u64().unwrap() - 14)
    );
    assert!(
        matches!(bounded.content.as_slice(), [ToolCallContent::Truncated { original_bytes, .. }]
        if *original_bytes > 3 * 64 * 1024)
    );
    assert!(bounded.raw_output.is_none());
    let size: i64 = Connection::open(&path)
        .unwrap()
        .query_row(
            "SELECT length(CAST(event_json AS BLOB)) FROM thread_log WHERE thread_id=?1 AND seq=3",
            [id.as_str()],
            |row| row.get(0),
        )
        .unwrap();
    assert!(size < 1024);
    drop(engine);
    let (engine, mut events) = start(config(&path)).unwrap();
    assert_eq!(replay(&engine, &mut events, &id, None).await, live);
    assert_eq!(bounded.payload.content_at, Some(Seq(3)));
    engine
        .send(Command::ReadToolContent {
            thread: id.clone(),
            seq: Seq(3),
            request: RequestId(92),
        })
        .unwrap();
    assert_eq!(
        next(&mut events).await,
        EngineEvent::ToolContent {
            thread: id,
            seq: Seq(3),
            request: RequestId(92),
            content: Some(content),
            raw_input: None,
        }
    );
}

#[tokio::test]
async fn first_prompt_and_title_commit_or_roll_back_together() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let (engine, mut events) = start(config(&path)).unwrap();
    let raw = Connection::open(&path).unwrap();
    raw.execute_batch(
        "CREATE TRIGGER refuse_title BEFORE UPDATE OF title ON threads
         WHEN NEW.title = 'An initial prompt'
         BEGIN SELECT RAISE(ABORT, 'injected title failure'); END;",
    )
    .unwrap();
    let start_prompt = |request| Command::StartThread {
        choice: Default::default(),
        request: RequestId(request),
        driver: DriverSpec::Scripted {
            script: "reply".into(),
        },
        parent: None,
        working_directory: None,
        permission_mode: PermissionMode::Ask,
        initial_prompt: Some("An initial prompt".into()),
    };

    let _ = engine.send(start_prompt(1));
    assert!(matches!(
        next(&mut events).await,
        EngineEvent::CommandRejected {
            request: Some(RequestId(1)),
            kind: RejectionKind::Storage,
            thread: None,
            ..
        }
    ));
    assert!(list(&engine, &mut events).await.is_empty());
    let count: i64 = raw
        .query_row("SELECT count(*) FROM thread_log", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 0);

    raw.execute_batch("DROP TRIGGER refuse_title").unwrap();
    let _ = engine.send(start_prompt(2));
    let EngineEvent::ThreadStarted {
        request: Some(RequestId(2)),
        thread,
    } = next(&mut events).await
    else {
        panic!("expected the retried thread to start");
    };
    let id = thread.id;
    let mut live = vec![live(&mut events, &id).await, live(&mut events, &id).await];
    assert_eq!(
        next(&mut events).await,
        EngineEvent::PromptAccepted {
            thread: id.clone(),
            request: RequestId(2),
            seq: Seq(2),
        }
    );
    live.extend(turn(&mut events, &id).await);
    assert_log(&live, 1);
    assert_eq!(
        live[1].event,
        ThreadEvent::UserMessage {
            text: "An initial prompt".into()
        }
    );
    assert!(
        live.iter()
            .any(|entry| matches!(entry.event, ThreadEvent::MessageChunk { .. }))
    );
    drop(engine);

    let (engine, mut events) = start(config(&path)).unwrap();
    let summary = &list(&engine, &mut events).await[0];
    assert_eq!(summary.title, "An initial prompt");
    assert_eq!(summary.activity, ThreadActivity::Idle);
    assert_eq!(replay(&engine, &mut events, &id, None).await, live);
}

#[tokio::test]
async fn restart_marks_an_initial_prompt_interrupted_before_driver_output() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let mut store = Store::open(&path).unwrap();
    let record = new_record("before-driver-output");
    let entries = [
        ThreadLogEntry {
            seq: Seq(1),
            time_ms: 1,
            event: ThreadEvent::PermissionModeChanged {
                requested: PermissionMode::Ask,
                effective: PermissionMode::Ask,
                cause: PermissionModeCause::Person,
            },
        },
        ThreadLogEntry {
            seq: Seq(2),
            time_ms: 1,
            event: ThreadEvent::UserMessage {
                text: "Saved before the driver starts".into(),
            },
        },
    ];
    // Persist precisely the state at the commit before the driver starts.
    let saved = store.create_thread_with_entries(&record, &entries).unwrap();
    assert_eq!(saved.activity, ThreadActivity::Running);
    drop(store);

    let (engine, mut events) = start(config(&path)).unwrap();
    let listed = list(&engine, &mut events).await;
    let recovered = listed
        .iter()
        .find(|thread| thread.info.id == record.info.id)
        .unwrap();
    assert_eq!(recovered.title, "Saved before the driver starts");
    assert_eq!(recovered.activity, ThreadActivity::Interrupted);
    let recovered = replay(&engine, &mut events, &record.info.id, None).await;
    assert_eq!(&recovered[..2], &entries);
    assert!(matches!(
        recovered[2].event,
        ThreadEvent::TurnEnd {
            reason: StopReason::Interrupted,
            ..
        }
    ));
    assert_log(&recovered, 1);
}

#[tokio::test]
async fn activity_order_survives_a_clock_correction_and_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let mut store = Store::open(&path).unwrap();
    let a = seed_thread(&mut store, "a");
    let b = seed_thread(&mut store, "b");
    for (id, time_ms) in [(&a, 86_460_000), (&b, 60_000)] {
        store
            .append(
                id,
                &ThreadLogEntry {
                    seq: Seq(1),
                    time_ms,
                    event: ThreadEvent::UserMessage {
                        text: id.to_string(),
                    },
                },
            )
            .unwrap();
        store
            .append(
                id,
                &ThreadLogEntry {
                    seq: Seq(2),
                    time_ms: time_ms - 1000,
                    event: ThreadEvent::TurnEnd {
                        failure: None,
                        stop_origin: None,
                        reason: StopReason::Completed,
                        detail: None,
                    },
                },
            )
            .unwrap();
        let saved = store.read_after(id, None).unwrap();
        assert!(saved[0].time_ms > saved[1].time_ms);
        assert_eq!(
            store.thread(id).unwrap().unwrap().summary().updated_at_ms,
            time_ms
        );
    }
    drop(store);
    let (engine, mut events) = start(config(&path)).unwrap();
    let threads = list(&engine, &mut events).await;
    assert_eq!(
        threads
            .iter()
            .map(|thread| &thread.info.id)
            .collect::<Vec<_>>(),
        [&b, &a]
    );
    assert!(threads[0].activity_order > threads[1].activity_order);
    assert!(threads[0].updated_at_ms < threads[1].updated_at_ms);
}

#[tokio::test]
async fn startup_repair_commits_all_pending_answers_and_the_turn_end_together() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let mut store = Store::open(&path).unwrap();
    let id = seed_thread(&mut store, "interrupted");
    let pending: Vec<_> = (2..=3)
        .map(|seq| ThreadLogEntry {
            seq: Seq(seq),
            time_ms: seq,
            event: ThreadEvent::PermissionRequest {
                target: None,
                id: PermissionId::new(seq.to_string()),
                tool_call: ToolCallId::new(seq.to_string()),
                options: vec![],
                subagent: None,
                grant: None,
            },
        })
        .collect();
    let mut prefix = vec![ThreadLogEntry {
        seq: Seq(1),
        time_ms: 1,
        event: ThreadEvent::UserMessage {
            text: "Open two requests".into(),
        },
    }];
    prefix.extend(pending);
    let batch: Vec<_> = prefix.iter().map(|entry| (&id, entry)).collect();
    store.append_batch(&batch).unwrap();
    drop(store);
    let raw = Connection::open(&path).unwrap();
    raw.execute_batch(
        "CREATE TRIGGER refuse_end BEFORE INSERT ON thread_log WHEN NEW.seq = 6
         BEGIN SELECT RAISE(ABORT, 'interrupted repair'); END;",
    )
    .unwrap();
    assert!(start(config(&path)).is_err());
    let store = Store::open(&path).unwrap();
    assert_eq!(store.read_after(&id, None).unwrap(), prefix);
    assert_eq!(
        store
            .thread(&id)
            .unwrap()
            .unwrap()
            .projection
            .pending_permissions
            .len(),
        2
    );
    drop(store);

    raw.execute_batch("DROP TRIGGER refuse_end").unwrap();
    let (engine, mut events) = start(config(&path)).unwrap();
    let repaired = replay(&engine, &mut events, &id, None).await;
    assert_eq!(&repaired[..3], prefix);
    assert_eq!(repaired.len(), 6);
    for (entry, seq) in repaired[3..5].iter().zip(2..=3) {
        assert!(matches!(&entry.event, ThreadEvent::PermissionResolved {
            id, outcome: PermissionOutcome::Cancelled, ..
        } if *id == PermissionId::new(seq.to_string())));
    }
    assert!(matches!(
        repaired[5].event,
        ThreadEvent::TurnEnd {
            reason: StopReason::Interrupted,
            ..
        }
    ));
    drop(engine);
    let (engine, mut events) = start(config(&path)).unwrap();
    assert_eq!(replay(&engine, &mut events, &id, None).await, repaired);
}
