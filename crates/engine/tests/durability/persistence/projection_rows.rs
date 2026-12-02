use super::*;

#[tokio::test]
async fn a_malformed_projection_is_rebuilt_from_its_own_log_when_listing_threads() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let mut store = Store::open(&path).unwrap();
    let damaged = seed_thread(&mut store, "damaged");
    let newer = seed_thread(&mut store, "newer");
    append_turn(&mut store, &damaged, Some(StopReason::Failed));
    drop(store);

    let raw = Connection::open(&path).unwrap();
    let bad_activity = "{not valid JSON";
    raw.execute(
        "UPDATE threads SET activity_json = ?1, pending_permissions_json = 'null' WHERE id = ?2",
        (bad_activity, damaged.as_str()),
    )
    .unwrap();
    let newer_activity = r#""waiting_for_a_future_harness""#;
    let newer_pending =
        r#"[{"id":"p","tool_call":"tool","title":"A tool","seq":1,"extra":{"value":1}}]"#;
    raw.execute(
        "UPDATE threads SET activity_json = ?1, pending_permissions_json = ?2 WHERE id = ?3",
        (newer_activity, newer_pending, newer.as_str()),
    )
    .unwrap();
    drop(raw);

    let (mut engine, mut events) = start(config(&path)).unwrap();
    let summaries = list(&engine, &mut events).await;
    let summary = summaries.iter().find(|row| row.info.id == damaged).unwrap();
    assert_eq!(summary.activity, ThreadActivity::Failed);
    assert_eq!(summary.title, "Rebuild me");
    let future = summaries.iter().find(|row| row.info.id == newer).unwrap();
    assert_eq!(future.activity, ThreadActivity::Unknown);
    assert_eq!(future.pending_permissions[0].title, "A tool");
    engine.shutdown();

    let raw = Connection::open(&path).unwrap();
    assert_eq!(
        saved_projection(&raw, &damaged),
        (bad_activity.into(), "null".into())
    );
    assert_eq!(
        saved_projection(&raw, &newer),
        (newer_activity.into(), newer_pending.into())
    );
}

#[tokio::test]
async fn startup_repairs_a_live_rebuilt_projection_but_leaves_an_incomplete_log_alone() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let mut store = Store::open(&path).unwrap();
    let repairable = seed_thread(&mut store, "repairable");
    let incomplete = seed_thread(&mut store, "incomplete");
    for id in [&repairable, &incomplete] {
        append_turn(&mut store, id, None);
        store
            .append(
                id,
                &ThreadLogEntry {
                    seq: Seq(2),
                    time_ms: 3,
                    event: ThreadEvent::PermissionRequest {
                        target: None,
                        id: PermissionId::new("permission"),
                        tool_call: ToolCallId::new("edit"),
                        options: vec![],
                        grant: None,
                        subagent: None,
                    },
                },
            )
            .unwrap();
    }
    drop(store);
    let raw = Connection::open(&path).unwrap();
    raw.execute("UPDATE threads SET pending_permissions_json = 'null'", [])
        .unwrap();
    raw.execute(
        "DELETE FROM thread_log WHERE thread_id = ?1 AND seq = 2",
        [incomplete.as_str()],
    )
    .unwrap();
    // Leave a later row so a missing tail or end cannot be mistaken for a complete turn.
    raw.execute("INSERT INTO thread_log (thread_id, seq, time_ms, event_json) VALUES (?1, 3, 4, '{\"type\":\"message_chunk\",\"text\":\"A reply\"}')", [incomplete.as_str()]).unwrap();
    drop(raw);

    let (mut engine, mut events) = start(config(&path)).unwrap();
    let summaries = list(&engine, &mut events).await;
    assert_eq!(summaries.len(), 2);
    let repaired = summaries
        .iter()
        .find(|row| row.info.id == repairable)
        .unwrap();
    assert_eq!(repaired.activity, ThreadActivity::Interrupted);
    assert!(repaired.pending_permissions.is_empty());
    engine.shutdown();

    let store = Store::open(&path).unwrap();
    let log = store.read_after(&repairable, Some(Seq(2))).unwrap();
    assert!(matches!(
        &log[..],
        [
            ThreadLogEntry {
                event: ThreadEvent::PermissionResolved {
                    outcome: PermissionOutcome::Cancelled,
                    ..
                },
                ..
            },
            ThreadLogEntry {
                event: ThreadEvent::TurnEnd {
                    reason: StopReason::Interrupted,
                    ..
                },
                ..
            }
        ]
    ));
    assert_eq!(store.last_seq(&incomplete).unwrap(), Some(Seq(3)));
    let raw = Connection::open(path).unwrap();
    assert_eq!(saved_projection(&raw, &incomplete).1, "null");
}

fn append_turn(store: &mut Store, thread: &ThreadId, stop: Option<StopReason>) {
    store
        .append(
            thread,
            &ThreadLogEntry {
                seq: Seq(1),
                time_ms: 2,
                event: ThreadEvent::UserMessage {
                    text: "Rebuild me".into(),
                },
            },
        )
        .unwrap();
    if let Some(reason) = stop {
        store
            .append(
                thread,
                &ThreadLogEntry {
                    seq: Seq(2),
                    time_ms: 3,
                    event: ThreadEvent::TurnEnd {
                        failure: None,
                        stop_origin: None,
                        reason,
                        detail: None,
                    },
                },
            )
            .unwrap();
    }
}

fn saved_projection(connection: &Connection, id: &ThreadId) -> (String, String) {
    connection
        .query_row(
            "SELECT activity_json, pending_permissions_json FROM threads WHERE id = ?1",
            [id.as_str()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}
