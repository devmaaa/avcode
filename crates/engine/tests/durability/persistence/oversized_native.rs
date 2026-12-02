use super::*;

#[test]
fn startup_keeps_an_oversized_legacy_native_finish_closed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!(
        "../../../../storage/src/schema/001_threads_and_logs.sql"
    ))
    .unwrap();
    db.execute_batch(
        r#"PRAGMA application_id = 0x41564344;
           PRAGMA user_version = 1;
           INSERT INTO threads (id, title, driver_json, created_at_ms, updated_at_ms)
           VALUES ('native', 'Native', '{"driver":"claude"}', 1, 1);
           INSERT INTO thread_log VALUES
           ('native', 1, 1, '{"type":"user_message","text":"go"}'),
           ('native', 2, 1, '{"type":"native_subagent_entry","id":"S","item":{"type":"tool_call","id":"x","title":"Run","kind":"execute","status":"in_progress"}}');
           INSERT INTO thread_log VALUES ('native', 3, 1,
           '{"type":"native_subagent_entry","id":"S","item":{"type":"tool_call_update","id":"x","content":[{"type":"terminal","output":"' ||
           printf('%.*c', 9 * 1024 * 1024, 'o') || '","exit_code":0}],"status":"completed"}}');"#,
    )
    .unwrap();
    drop(db);
    drop(start(config(&path)).unwrap());
    let store = Store::open(&path).unwrap();
    let repaired = store
        .read_after(&ThreadId::new("native"), Some(Seq(3)))
        .unwrap();
    assert!(matches!(
        repaired.as_slice(),
        [ThreadLogEntry {
            seq: Seq(4),
            event: ThreadEvent::TurnEnd {
                reason: StopReason::Interrupted,
                ..
            },
            ..
        }]
    ));
}
