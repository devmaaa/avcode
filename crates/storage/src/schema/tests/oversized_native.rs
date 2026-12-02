use std::path::Path;

use avcode_events::{Seq, ThreadId};
use rusqlite::Connection;

use super::super::{APPLICATION_ID, MIGRATIONS};
use crate::Store;

fn legacy_store(path: &Path, bytes: i64) {
    let db = Connection::open(path).unwrap();
    for &(version, sql) in &MIGRATIONS[..10] {
        db.execute_batch(sql).unwrap();
        db.pragma_update(None, "user_version", version).unwrap();
    }
    db.pragma_update(None, "application_id", APPLICATION_ID)
        .unwrap();
    db.execute_batch(
        r#"INSERT INTO threads (id, title, driver_json, created_at_ms, updated_at_ms)
           VALUES ('n', 'N', '{"driver":"claude"}', 1, 1);
           INSERT INTO thread_log VALUES
           ('n', 1, 1, '{"type":"user_message","text":"go"}'),
           ('n', 2, 1, '{"type":"native_subagent_entry","id":"S","item":{"type":"tool_call","id":"x","title":"Run","kind":"execute","status":"in_progress"}}');"#,
    ).unwrap();
    // Put status after the oversized payload. Legacy event field order can vary.
    db.execute(
        r#"INSERT INTO thread_log VALUES ('n', 3, 1,
           '{"type":"native_subagent_entry","id":"S","item":{"type":"tool_call_update","id":"x","content":[{"type":"terminal","output":"' ||
           printf('%.*c', ?1, 'o') || '","exit_code":0}],"status":"completed"}}')"#,
        [bytes],
    ).unwrap();
}

#[test]
fn native_finish_is_backfilled_even_above_the_review_limit() {
    for bytes in [1024, 9 * 1024 * 1024] {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("threads.sqlite");
        legacy_store(&path, bytes);
        check_finished(&path, bytes > crate::tool_payload::REVIEW_BYTES);
    }
}

#[test]
fn repairs_a_schema_18_index_that_missed_an_oversized_finish() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("threads.sqlite");
    legacy_store(&path, 9 * 1024 * 1024);
    drop(Store::open(&path).unwrap());
    let db = Connection::open(&path).unwrap();
    db.execute_batch(concat!(
        include_str!("../../../tests/rewind_control.sql"),
        "DROP TABLE oversized_native_entries;
         INSERT INTO native_restart_work VALUES ('n', 'S', 1, 'x', 2);
         PRAGMA user_version = 18;"
    ))
    .unwrap();
    drop(db);
    check_finished(&path, true);
}

fn check_finished(path: &Path, oversized: bool) {
    let store = Store::open(path).unwrap();
    let thread = ThreadId::new("n");
    assert!(
        store.native_restart_work(&thread).unwrap().tools.is_empty(),
        "a completed native tool was indexed as open"
    );
    let restart = store.read_for_restart(&thread, Some(Seq(2))).unwrap();
    assert_eq!(restart.is_empty(), oversized);
    assert_eq!(store.last_seq(&thread).unwrap(), Some(Seq(3)));
}
