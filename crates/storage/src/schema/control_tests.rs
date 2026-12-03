use std::path::Path;

use avcode_events::{PermissionMode, Seq, ThreadEvent, ThreadId};
use rusqlite::{Connection, params};

use super::{APPLICATION_ID, CURRENT_VERSION, MIGRATIONS, compact, version};
use crate::Store;

const EVENTS: &[&str] = &[
    r#"{"type":"permission_mode_changed","requested":"ask","effective":"ask","cause":"person"}"#,
    r#"{"type":"user_message","text":"Read the saved report"}"#,
    r#"{"type":"permission_request","id":"p1","tool_call":"one","options":[{"id":"whole","label":"Allow in thread","kind":"allow_always"}],"grant":"exact command"}"#,
    r#"{"type":"permission_resolved","id":"p1","outcome":{"outcome":"selected","option":"whole"},"by":"person"}"#,
    r#"{"type":"turn_end","reason":"completed"}"#,
    r#"{"type":"permission_mode_waiting","requested":"accept_edits"}"#,
];

#[test]
fn every_previous_schema_prepares_on_first_use() {
    for earlier in 1..CURRENT_VERSION {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("threads.sqlite");
        prior_database(&path, earlier);
        let mut store = Store::open(&path).unwrap();
        let thread = ThreadId::new("old");
        assert_eq!(version(&store.connection).unwrap(), CURRENT_VERSION);
        assert!(
            store.control_summary(&thread).unwrap().is_none(),
            "schema {earlier}"
        );
        let control = store.prepare_control(&thread).unwrap();
        assert_eq!(control.last, Some(Seq(6)), "schema {earlier}");
        assert_eq!(
            control.waiting_mode,
            Some(PermissionMode::AcceptEdits),
            "schema {earlier}"
        );
        assert_eq!(control.turn, None, "schema {earlier}");
        assert!(
            store.has_thread_grant(&thread, "exact command").unwrap(),
            "schema {earlier}"
        );
        assert!(matches!(
            store.read_after(&thread, None).unwrap()[1].event,
            ThreadEvent::UserMessage { .. }
        ));
        let reopened = Store::open(&path).unwrap();
        assert_eq!(
            reopened.control_summary(&thread).unwrap().unwrap().last,
            control.last
        );
    }
}

fn prior_database(path: &Path, earlier: i32) {
    let mut connection = Connection::open(path).unwrap();
    connection
        .pragma_update(None, "application_id", APPLICATION_ID)
        .unwrap();
    connection.execute_batch(MIGRATIONS[0].1).unwrap();
    connection
        .execute(
            r#"INSERT INTO threads (id, driver_json, title, created_at_ms, updated_at_ms)
           VALUES ('old','{"driver":"scripted","script":"tour"}','Saved thread',1,6)"#,
            [],
        )
        .unwrap();
    for (index, event) in EVENTS.iter().enumerate() {
        connection
            .execute(
                "INSERT INTO thread_log VALUES ('old',?1,?1,?2)",
                params![(index + 1) as i64, event],
            )
            .unwrap();
    }
    for &(number, sql) in &MIGRATIONS[1..] {
        if number <= earlier {
            connection.execute_batch(sql).unwrap();
        }
    }
    if earlier >= 15 {
        let transaction = connection.transaction().unwrap();
        compact::rebuild(&transaction, true).unwrap();
        transaction.commit().unwrap();
    }
    for (number, sql) in [
        (16, include_str!("016_terminal_checkpoints.sql")),
        (17, include_str!("017_deleted_thread_sequences.sql")),
        (18, include_str!("018_native_restart_work.sql")),
        (19, include_str!("019_oversized_native_entries.sql")),
    ] {
        if number <= earlier {
            connection.execute_batch(sql).unwrap();
        }
    }
    connection
        .pragma_update(None, "user_version", earlier)
        .unwrap();
}

#[test]
fn control_write_failures_leave_the_log_and_facts_at_the_previous_commit() {
    use avcode_events::{DelegationResult, ThreadLogEntry};

    for (table, action) in [
        ("thread_grants", "INSERT"),
        ("pending_thread_grants", "INSERT"),
        ("native_owners", "INSERT"),
        ("open_tools", "INSERT"),
        ("threads", "UPDATE OF control_last_seq"),
        ("assignment_results", "INSERT"),
    ] {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("threads.sqlite");
        prior_database(&path, CURRENT_VERSION - 1);
        let mut store = Store::open(&path).unwrap();
        let thread = ThreadId::new("old");
        store.prepare_control(&thread).unwrap();
        let raw = Connection::open(&path).unwrap();
        raw.execute_batch(&format!(
            "CREATE TRIGGER fail_control BEFORE {action} ON {table} BEGIN SELECT RAISE(ABORT, 'test'); END;"
        )).unwrap();
        let new_request = EVENTS[2].replace("exact command", "new command");
        let entries: Vec<_> = [
            EVENTS[1],
            &new_request,
            EVENTS[3],
            r#"{"type":"native_subagent_entry","id":"new-native","item":{"type":"message_chunk","text":"new"}}"#,
            r#"{"type":"tool_call","id":"new-tool","title":"Read","kind":"read","status":"in_progress"}"#,
            EVENTS[4],
        ].into_iter().enumerate().map(|(index, json)| ThreadLogEntry {
            seq: Seq(index as u64 + 7), time_ms: index as u64 + 7, event: serde_json::from_str(json).unwrap(),
        }).collect();
        let result = crate::AssignmentResult {
            opening: Seq(7),
            result: DelegationResult {
                child_end: Some(Seq(12)),
                ..Default::default()
            },
        };
        let batch: Vec<_> = entries.iter().map(|entry| (&thread, entry)).collect();
        assert!(
            store
                .append_with_results(&batch, &[], &[(&thread, &result)])
                .is_err(),
            "{table}"
        );
        let reader = Store::open_read_only(&path).unwrap();
        assert_eq!(reader.last_seq(&thread).unwrap(), Some(Seq(6)));
        assert_eq!(
            reader.control_summary(&thread).unwrap().unwrap().last,
            Some(Seq(6))
        );
        assert!(!reader.has_thread_grant(&thread, "new command").unwrap());
        assert_eq!(
            reader.native_owner(&thread, None, "new-native").unwrap(),
            Default::default()
        );
        assert!(reader.open_tools(&thread).unwrap().is_empty());
        assert!(reader.assignment_result(&thread, Seq(7)).unwrap().is_none());
        raw.execute_batch("DROP TRIGGER fail_control;").unwrap();
        store
            .append_with_results(&batch, &[], &[(&thread, &result)])
            .unwrap();
        assert!(reader.has_thread_grant(&thread, "new command").unwrap());
        assert_eq!(
            reader.assignment_result(&thread, Seq(7)).unwrap(),
            Some(result.result)
        );
    }
}

#[test]
#[ignore = "measures the schema-only upgrade on a generated one GiB database"]
#[expect(clippy::print_stdout, reason = "prints the measured migration")]
fn measure_control_migration_gib() {
    use std::time::Instant;
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("threads.sqlite");
    prior_database(&path, CURRENT_VERSION - 1);
    let raw = Connection::open(&path).unwrap();
    raw.execute_batch(
        r#"WITH RECURSIVE source(seq, body) AS (
           SELECT 7, '{"type":"message_chunk","text":"' || printf('%.*c', 3990, 'x') || '"}'
           UNION ALL SELECT seq + 1, body FROM source WHERE seq < 262000
           )
           INSERT INTO thread_log (thread_id, seq, time_ms, event_json)
           SELECT 'old', seq, seq, body FROM source;"#,
    )
    .unwrap();
    drop(raw);
    let before = std::fs::metadata(&path).unwrap().len();
    let started = Instant::now();
    let store = Store::open(&path).unwrap();
    let elapsed = started.elapsed().as_secs_f64() * 1000.;
    assert!(
        store
            .control_summary(&ThreadId::new("old"))
            .unwrap()
            .is_none()
    );
    assert_eq!(version(&store.connection).unwrap(), CURRENT_VERSION);
    drop(store);
    let after = std::fs::metadata(&path).unwrap().len();
    println!(
        "migration: {before} -> {after} bytes, {elapsed:.3} ms including startup integrity check"
    );
}
