use std::path::Path;
use std::process::{self, Command};
use std::sync::mpsc;
use std::time::Duration;

use avcode_events::{Seq, ThreadId};

use super::*;
use crate::Store;

fn old_database(path: &Path) {
    let connection = Connection::open(path).unwrap();
    connection.execute_batch(MIGRATIONS[0].1).unwrap();
    connection
        .execute_batch(
            "PRAGMA application_id = 0x41564344;
         PRAGMA user_version = 1;
         INSERT INTO threads (id, driver_json, title, created_at_ms, updated_at_ms)
         VALUES ('original', '{\"driver\":\"scripted\",\"script\":\"tour\"}', 'Original', 1, 1);
         INSERT INTO thread_log VALUES ('original', 1, 1, '{\"type\":\"unknown\"}');",
        )
        .unwrap();
}

#[test]
fn migration_is_atomic_across_process_exit() {
    const CHILD: &str = "AVCODE_TEST_INTERRUPTED_MIGRATION";
    if let Some(path) = std::env::var_os(CHILD) {
        let mut connection = Connection::open(path).unwrap();
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        migrate_transaction(&transaction, || {}).unwrap();
        assert_eq!(version(&transaction).unwrap(), CURRENT_VERSION);
        process::exit(73);
    }

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    old_database(&path);
    let child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "schema::tests::migration_is_atomic_across_process_exit",
        ])
        .env(CHILD, &path)
        .output()
        .unwrap();
    assert_eq!(child.status.code(), Some(73), "{child:?}");
    let connection = Connection::open(&path).unwrap();
    assert_eq!(version(&connection).unwrap(), 1);
    assert!(
        connection
            .prepare("SELECT activity_order FROM threads")
            .is_err()
    );
    drop(connection);

    let store = Store::open(&path).unwrap();
    assert_eq!(
        store.last_seq(&ThreadId::new("original")).unwrap(),
        Some(Seq(1))
    );
    assert_eq!(version(&store.connection).unwrap(), CURRENT_VERSION);
}

#[test]
fn competing_migrations_recheck_the_version_under_the_write_lock() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    old_database(&path);
    let mut first = Connection::open(&path).unwrap();
    let transaction = first
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    let (blocked, waiting) = mpsc::channel();
    let (committed, ready) = mpsc::channel();
    let second_path = path.clone();
    let second = std::thread::spawn(move || {
        let mut second = Connection::open(second_path).unwrap();
        assert_eq!(version(&second).unwrap(), 1);
        second
            .busy_handler(Some(move |attempt| {
                attempt == 0 && blocked.send(()).is_ok() && ready.recv().is_ok()
            }))
            .unwrap();
        migrate(&mut second, || {}).unwrap();
        assert_eq!(version(&second).unwrap(), CURRENT_VERSION);
    });
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    migrate_transaction(&transaction, || {}).unwrap();
    transaction.commit().unwrap();
    committed.send(()).unwrap();
    second.join().unwrap();
    let store = Store::open(&path).unwrap();
    assert_eq!(
        store.last_seq(&ThreadId::new("original")).unwrap(),
        Some(Seq(1))
    );
}

#[test]
fn a_version_ten_log_migrates_without_rewriting_its_tool_events() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    old_database(&path);
    let old = Connection::open(&path).unwrap();
    for &(number, sql) in MIGRATIONS
        .iter()
        .filter(|(number, _)| (2..=10).contains(number))
    {
        old.execute_batch(sql).unwrap();
        old.pragma_update(None, "user_version", number).unwrap();
    }
    let text = "🦀".repeat(75_000);
    let json = serde_json::json!({
        "type":"tool_call","id":"review","title":"Review","content":[{"type":"text","text":text}]
    })
    .to_string();
    old.execute("INSERT INTO thread_log VALUES ('original',2,2,?1)", [&json])
        .unwrap();
    drop(old);
    let store = Store::open(&path).unwrap();
    let id = ThreadId::new("original");
    assert_eq!(version(&store.connection).unwrap(), CURRENT_VERSION);
    assert_eq!(store.last_seq(&id).unwrap(), Some(Seq(2)));
    let page = store
        .read_page(
            &id,
            None,
            avcode_events::ReplayPage {
                before: None,
                limit: 10,
                forward: false,
            },
        )
        .unwrap();
    assert!(
        matches!(&page.entries.last().unwrap().event, avcode_events::ThreadEvent::ToolCall(call)
        if call.payload.content_at == Some(Seq(2)))
    );
    assert_eq!(
        store.read_tool_content(&id, Seq(2)).unwrap(),
        Some(vec![avcode_events::ToolCallContent::Text { text }])
    );
    let mut statement = store
        .connection
        .prepare("SELECT event_json, codec, decoded_bytes FROM thread_log WHERE seq=2")
        .unwrap();
    let retained = statement
        .query_row([], |row| {
            let mut decoder = crate::frame::Decoder::default();
            Ok(decoder.read(row, 0, 8 << 20, 8 << 20)?.unwrap().to_vec())
        })
        .unwrap();
    assert_eq!(retained, json.as_bytes());
}

/// A database at `version` with threads whose logs end their last turns
/// in different ways, written before avcode kept the ending.
fn database_with_endings(path: &Path, version: i32) {
    old_database(path);
    let old = Connection::open(path).unwrap();
    for &(number, sql) in MIGRATIONS
        .iter()
        .filter(|(number, _)| (2..=version).contains(number))
    {
        old.execute_batch(sql).unwrap();
        old.pragma_update(None, "user_version", number).unwrap();
    }
    let user = r#"{"type":"user_message","text":"Check"}"#;
    let threads: [(&str, &[&str]); 6] = [
        (
            "done",
            &[user, r#"{"type":"turn_end","reason":"completed"}"#],
        ),
        (
            "cancelled",
            &[
                user,
                r#"{"type":"turn_end","reason":"cancelled","stop_origin":"cancelled_delegation"}"#,
            ],
        ),
        (
            "failed",
            &[
                user,
                r#"{"type":"turn_end","reason":"failed","detail":"Crashed"}"#,
            ],
        ),
        (
            "repaired",
            &[
                user,
                r#"{"type":"turn_end","reason":"cancelled","detail":"The previous turn was interrupted before it could finish."}"#,
            ],
        ),
        // A turn began after the last end: its ending is not known.
        (
            "again",
            &[user, r#"{"type":"turn_end","reason":"completed"}"#, user],
        ),
        ("never", &[r#"{"type":"unknown"}"#]),
    ];
    for (id, events) in threads {
        old.execute(
            "INSERT INTO threads (id, driver_json, title, created_at_ms, updated_at_ms)
             VALUES (?1, '{\"driver\":\"scripted\",\"script\":\"tour\"}', ?1, 1, 1)",
            [id],
        )
        .unwrap();
        for (seq, event) in events.iter().enumerate() {
            old.execute(
                "INSERT INTO thread_log VALUES (?1, ?2, ?2, ?3)",
                rusqlite::params![id, seq as i64 + 1, event],
            )
            .unwrap();
        }
    }
}

fn ending(
    store: &Store,
    id: &str,
) -> Option<(avcode_events::StopReason, Option<avcode_events::StopOrigin>)> {
    let record = store.thread(&ThreadId::new(id)).unwrap().unwrap();
    record
        .summary()
        .last_turn_end
        .map(|end| (end.reason, end.origin))
}

/// Threads saved before avcode kept how a turn ended read their ending from
/// the log after the upgrade, from version 11 and from a version 12 that
/// added the column empty; a log that cannot tell leaves it unknown.
#[test]
fn an_upgrade_fills_how_each_saved_turn_ended() {
    use avcode_events::{StopOrigin, StopReason};
    for version in [11, 12] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("threads.sqlite");
        database_with_endings(&path, version);
        let store = Store::open(&path).unwrap();
        assert_eq!(super::version(&store.connection).unwrap(), CURRENT_VERSION);
        assert_eq!(
            ending(&store, "done"),
            Some((StopReason::Completed, None)),
            "{version}"
        );
        assert_eq!(
            ending(&store, "cancelled"),
            Some((StopReason::Cancelled, Some(StopOrigin::CancelledDelegation))),
            "{version}"
        );
        assert_eq!(
            ending(&store, "failed"),
            Some((StopReason::Failed, None)),
            "{version}"
        );
        assert_eq!(
            ending(&store, "repaired"),
            Some((StopReason::Interrupted, None)),
            "{version}"
        );
        assert_eq!(ending(&store, "again"), None, "{version}");
        assert_eq!(ending(&store, "never"), None, "{version}");
    }
}

/// A fill that fails part of the way leaves the database as it was: still
/// at version 12, no row filled.
#[test]
fn a_failed_fill_leaves_the_database_as_it_was() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    database_with_endings(&path, 12);
    let old = Connection::open(&path).unwrap();
    old.execute_batch(
        "CREATE TRIGGER refuse_failed BEFORE UPDATE OF last_turn_end_json ON threads
         WHEN NEW.id = 'failed' BEGIN SELECT RAISE(ABORT, 'refused'); END;",
    )
    .unwrap();
    drop(old);
    assert!(Store::open(&path).is_err());
    let after = Connection::open(&path).unwrap();
    let version: i32 = after
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    let filled: i64 = after
        .query_row(
            "SELECT count(*) FROM threads WHERE last_turn_end_json IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!((version, filled), (12, 0));
}

/// A database of the previous version opens with every stop read as not
/// requested; a running turn's stop survives a reopen with the turn; a value
/// a newer avcode wrote in the column reads as not requested.
#[test]
fn a_version_thirteen_database_reads_no_stop_and_keeps_a_new_one() {
    use avcode_events::{ThreadEvent, ThreadLogEntry};

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    database_with_endings(&path, 13);
    let mut store = Store::open(&path).unwrap();
    assert_eq!(version(&store.connection).unwrap(), CURRENT_VERSION);
    let records = store.list_threads().unwrap();
    assert!(!records.is_empty());
    assert!(
        records
            .iter()
            .all(|record| !record.summary().stop_requested)
    );

    let id = ThreadId::new("done");
    for (seq, event) in [
        (
            3,
            ThreadEvent::UserMessage {
                text: "Again".into(),
            },
        ),
        (4, ThreadEvent::TurnStopRequested),
    ] {
        let entry = ThreadLogEntry {
            seq: Seq(seq),
            time_ms: seq,
            event,
        };
        store.append(&id, &entry).unwrap();
    }
    drop(store);
    let store = Store::open(&path).unwrap();
    let record = store.thread(&id).unwrap().unwrap();
    assert!(record.summary().stop_requested, "the turn still runs");

    // The table is strict, so a newer avcode can write only integers.
    for newer in [7, 2, -1] {
        store
            .connection
            .execute(
                "UPDATE threads SET stop_requested = ?1 WHERE id = 'done'",
                [newer],
            )
            .unwrap();
        let record = store.thread(&id).unwrap().unwrap();
        assert!(!record.summary().stop_requested, "{newer}");
    }
}

#[test]
fn a_version_fourteen_log_moves_to_a_rowid_table() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    database_with_endings(&path, 14);
    let store = Store::open(&path).unwrap();
    let without_rowid: bool = store
        .connection
        .query_row(
            "SELECT wr FROM pragma_table_list('thread_log')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!without_rowid);
    assert_eq!(
        store.last_seq(&ThreadId::new("done")).unwrap(),
        Some(Seq(2))
    );
}

#[test]
fn a_compressed_entry_is_saved_with_its_codec() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    database_with_endings(&path, 14);
    let mut store = Store::open(&path).unwrap();
    let thread = ThreadId::new("done");
    let entry = avcode_events::ThreadLogEntry {
        seq: Seq(3),
        time_ms: 3,
        event: avcode_events::ThreadEvent::MessageChunk {
            text: "compressible answer text ".repeat(1024),
        },
    };
    store.append(&thread, &entry).unwrap();
    let saved_bytes: i64 = store
        .connection
        .query_row(
            "SELECT octet_length(event_json) FROM thread_log WHERE thread_id = 'done' AND seq = 3",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(saved_bytes < 256, "stored {saved_bytes} bytes");
    assert_eq!(store.read_after(&thread, Some(Seq(2))).unwrap(), [entry]);
}

mod oversized_native;
