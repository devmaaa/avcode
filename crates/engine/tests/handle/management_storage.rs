use rusqlite::Connection;

use super::*;

#[tokio::test]
async fn refusing_the_first_prompt_rolls_back_the_record_and_mode() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("threads.sqlite");
    let (engine, mut events) = start(EngineConfig::default().database_path(&file)).unwrap();
    let db = Connection::open(&file).unwrap();
    db.execute_batch(
        "CREATE TRIGGER fail_prompt BEFORE INSERT ON thread_log WHEN new.seq = 2
                      BEGIN SELECT RAISE(ABORT, 'write refused'); END;",
    )
    .unwrap();
    let _ = engine.send(start_command(
        2,
        None,
        MARKDOWN_TOUR,
        Some("Save both entries"),
    ));
    rejected(&mut events, 2, RejectionKind::Storage).await;
    assert!(list(&engine, &mut events, true).await.is_empty());
    assert_eq!(
        db.query_row("SELECT count(*) FROM thread_log", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn management_write_failures_reject_each_request_and_preserve_the_subtree() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("threads.sqlite");
    let (engine, mut events) = start(EngineConfig::default().database_path(&file)).unwrap();
    let _ = engine.send(start_command(1, None, MARKDOWN_TOUR, None));
    let root = started(&mut events).await;
    let _ = engine.send(start_command(2, Some(root.clone()), MARKDOWN_TOUR, None));
    let child = started(&mut events).await;
    let baseline = list(&engine, &mut events, true).await;
    let db = Connection::open(&file).unwrap();
    db.execute_batch(&format!(
        "CREATE TRIGGER fail_update BEFORE UPDATE ON threads WHEN new.id = '{child}'
         BEGIN SELECT RAISE(ABORT, 'write refused'); END;
         CREATE TRIGGER fail_delete BEFORE DELETE ON threads WHEN old.id = '{child}'
         BEGIN SELECT RAISE(ABORT, 'delete refused'); END;"
    ))
    .unwrap();
    let id = |number| Some(RequestId(number));
    for (request, command) in [
        (
            10,
            Command::RenameThread {
                thread: child.clone(),
                title: "My title".into(),
                request: id(10),
            },
        ),
        (
            11,
            Command::SetThreadPinned {
                thread: child.clone(),
                pinned: true,
                request: id(11),
            },
        ),
        (
            12,
            Command::SetThreadArchived {
                thread: root.clone(),
                archived: true,
                request: id(12),
            },
        ),
        (
            13,
            Command::MarkThreadRead {
                thread: child.clone(),
                through: Seq::FIRST,
                request: id(13),
            },
        ),
        (
            14,
            Command::MarkThreadUnread {
                thread: child.clone(),
                request: id(14),
            },
        ),
        (
            15,
            Command::DeleteThread {
                thread: root.clone(),
                request: id(15),
            },
        ),
    ] {
        let _ = engine.send(command);
        assert!(
            matches!(receive(&mut events).await, EngineEvent::CommandRejected {
            request: Some(RequestId(number)), kind: RejectionKind::Storage, ..
        } if number == request)
        );
        assert_eq!(list(&engine, &mut events, true).await, baseline);
    }
    for thread in [&root, &child] {
        assert_eq!(replay(&engine, &mut events, thread).await.len(), 1);
    }
}

#[tokio::test]
async fn deletion_checks_a_prompt_already_sent_to_the_thread_task() {
    let (engine, mut events) =
        start(EngineConfig::default().script("waiting", waiting_script())).unwrap();
    let _ = engine.send(start_command(1, None, "waiting", None));
    let thread = started(&mut events).await;
    let _ = engine.send(Command::SendPrompt {
        thread: thread.clone(),
        text: "Work is queued".into(),
        request: Some(RequestId(2)),
    });
    let _ = engine.send(Command::DeleteThread {
        thread: thread.clone(),
        request: Some(RequestId(3)),
    });
    rejected(&mut events, 3, RejectionKind::SubtreeTurnRunning).await;
    let summary = list(&engine, &mut events, false).await.remove(0);
    assert_eq!(summary.info.id, thread);
    assert!(matches!(
        summary.activity,
        ThreadActivity::Running | ThreadActivity::WaitingForPermission
    ));
}

#[tokio::test]
async fn old_records_backfill_before_listing_and_preserve_the_legacy_turn_end() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("threads.sqlite");
    let legacy = Connection::open(&file).unwrap();
    for migration in [
        include_str!("../../../storage/src/schema/001_threads_and_logs.sql"),
        include_str!("../../../storage/src/schema/002_thread_indexes.sql"),
        include_str!("../../../storage/src/schema/003_permission_mode.sql"),
    ] {
        legacy.execute_batch(migration).unwrap();
    }
    let old_end = r#"{"type":"turn_end","reason":"cancelled","detail":"The previous turn was interrupted before it could finish."}"#;
    legacy.execute_batch(r##"
        PRAGMA application_id = 0x41564344;
        PRAGMA user_version = 3;
        INSERT INTO threads (id, driver_json, title, model, created_at_ms, updated_at_ms)
            VALUES ('old', '{"driver":"scripted","script":"unavailable"}', 'Old', 'saved-model', 10, 12);
        INSERT INTO thread_log (thread_id, seq, time_ms, event_json)
            VALUES ('old', 1, 10, '{"type":"user_message","text":"# Existing **prompt**"}');
        INSERT INTO threads (id, driver_json, title, created_at_ms, updated_at_ms)
            VALUES ('unfinished', '{"driver":"scripted","script":"unavailable"}', 'Existing', 11, 14);
        INSERT INTO thread_log (thread_id, seq, time_ms, event_json)
            VALUES ('unfinished', 1, 11, '{"type":"user_message","text":"Restore me"}'),
                   ('unfinished', 2, 12, '{"type":"permission_request","id":"p2","tool_call":"tool","options":[]}');
    "##).unwrap();
    legacy.execute("INSERT INTO thread_log (thread_id, seq, time_ms, event_json) VALUES ('old', 2, 12, ?1)", [old_end]).unwrap();
    drop(legacy);

    let (engine, mut events) = start(EngineConfig::default().database_path(&file)).unwrap();
    let rows = list(&engine, &mut events, false).await;
    let old = rows
        .iter()
        .find(|row| row.info.id.as_str() == "old")
        .unwrap();
    assert_eq!(old.title, "Existing prompt");
    assert_eq!(old.model.as_deref(), Some("saved-model"));
    assert_eq!(old.activity, ThreadActivity::Interrupted);
    assert!(!old.unread);
    assert!(!old.pinned && !old.archived && !old.title_is_manual);
    let unfinished = rows
        .iter()
        .find(|row| row.info.id.as_str() == "unfinished")
        .unwrap();
    assert_eq!(unfinished.activity, ThreadActivity::Interrupted);
    assert!(unfinished.unread && unfinished.pending_permissions.is_empty());
    assert!(unfinished.turn_started_at_ms.is_none());
    let entries = replay(&engine, &mut events, &unfinished.info.id).await;
    assert_eq!(entries.len(), 4);
    assert!(matches!(
        entries[2].event,
        ThreadEvent::PermissionResolved {
            outcome: PermissionOutcome::Cancelled,
            ..
        }
    ));
    assert!(matches!(
        entries[3].event,
        ThreadEvent::TurnEnd {
            reason: StopReason::Interrupted,
            ..
        }
    ));
    let db = Connection::open(&file).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT event_json FROM thread_log WHERE thread_id = 'old' AND seq = 2",
            [],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        old_end
    );
}
