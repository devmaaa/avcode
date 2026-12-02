use std::path::Path;
use std::process::{self, Command};

use avcode_events::{ReplayPage, Seq, ThreadEvent, ThreadId};
use rusqlite::{Connection, params};

use super::{APPLICATION_ID, CURRENT_VERSION, MIGRATIONS, compaction, version};
use crate::{Store, frame::Decoder};

const CHILD_PATH: &str = "AVCODE_TEST_COMPACT_PATH";
const CHILD_STEP: &str = "AVCODE_TEST_COMPACT_STEP";

pub(super) fn interrupt_compaction(step: &str) {
    if std::env::var(CHILD_STEP).as_deref() == Ok(step) {
        process::exit(73);
    }
}

pub(super) fn previous_store(path: &Path) {
    let connection = Connection::open(path).unwrap();
    connection
        .execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")
        .unwrap();
    for &(number, sql) in MIGRATIONS {
        connection.execute_batch(sql).unwrap();
        connection
            .pragma_update(None, "user_version", number)
            .unwrap();
    }
    connection
        .pragma_update(None, "application_id", APPLICATION_ID)
        .unwrap();
    connection
        .execute_batch(
            r#"PRAGMA ignore_check_constraints = ON;
           INSERT INTO threads (id, title, driver_json, created_at_ms, updated_at_ms)
             VALUES ('root', 'Root', '{"driver":"scripted","script":"tour"}', 1, 1);
           INSERT INTO threads (id, title, parent_id, driver_json, created_at_ms, updated_at_ms)
             VALUES ('child', 'Child', 'root', '{"driver":"scripted","script":"tour"}', 1, 1);
           INSERT INTO thread_log VALUES
             ('root', 1, 9, '{"type":"user_message","text":"Inspect the change"}'),
             ('child', 2, 4, '{"type":"tool_call","id":"review","title":"Review"}'),
             ('child', 4, 3, '{"type":"turn_end","reason":"completed"}');"#,
        )
        .unwrap();
    let future = format!(
        r#"{{ "type": "future_event", "extra": [9007199254740993, "{}"] }}"#,
        "text ".repeat(200)
    );
    let malformed = format!("{{malformed{}", " body".repeat(200));
    connection
        .execute(
            "INSERT INTO thread_log VALUES ('root', 2, 7, ?1), ('root', 4, 10, ?2)",
            params![future, malformed],
        )
        .unwrap();
    let original = serde_json::json!({
        "type": "tool_call",
        "id": "review",
        "title": "Review",
        "raw_input": "x".repeat((8 << 20) - 512),
    })
    .to_string();
    connection
        .execute(
            "INSERT INTO tool_payloads VALUES ('child', 2, ?1)",
            [original],
        )
        .unwrap();
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct SavedRow {
    thread: String,
    seq: i64,
    clock: Option<i64>,
    body: Vec<u8>,
}

pub(super) fn read_bodies(connection: &Connection, originals: bool) -> Vec<SavedRow> {
    let table = if originals {
        "tool_payloads"
    } else {
        "thread_log"
    };
    let clock = if originals { "NULL" } else { "time_ms" };
    let framing = if version(connection).unwrap() == 14 {
        "0, NULL"
    } else {
        "codec, decoded_bytes"
    };
    let mut statement = connection.prepare(&format!(
        "SELECT thread_id, seq, {clock}, event_json, {framing} FROM {table} ORDER BY thread_id, seq",
    )).unwrap();
    let mut decoder = Decoder::default();
    statement
        .query_map([], |row| {
            Ok(SavedRow {
                thread: row.get(0)?,
                seq: row.get(1)?,
                clock: row.get(2)?,
                body: decoder.read(row, 3, 8 << 20, 8 << 20)?.unwrap().to_vec(),
            })
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn previous_store_preserves_bytes_and_addresses_with_or_without_compaction() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    previous_store(&path);
    let mut raw = Connection::open(&path).unwrap();
    raw.pragma_update(None, "foreign_keys", true).unwrap();
    let log = read_bodies(&raw, false);
    let originals = read_bodies(&raw, true);
    let mut notices = 0;
    super::migrate(&mut raw, || notices += 1).unwrap();
    assert_eq!(notices, 1);
    let pending = |connection: &Connection| {
        connection
            .query_row("SELECT count(*) FROM thread_store_maintenance", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap()
    };
    assert_eq!(pending(&raw), 1);
    compaction::compact(&raw, || Some(1), || panic!("low disk started compaction")).unwrap();
    assert_eq!(pending(&raw), 1);
    assert_eq!(read_bodies(&raw, false), log);
    assert_eq!(read_bodies(&raw, true), originals);
    compaction::compact(&raw, || Some(u64::MAX), || notices += 1).unwrap();
    assert_eq!(notices, 2);
    assert_eq!(pending(&raw), 0);
    assert_eq!(read_bodies(&raw, false), log);
    assert_eq!(read_bodies(&raw, true), originals);
    assert!(
        !raw.prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap()
    );
    drop(raw);

    check_reopened_store(&path);
}

fn check_reopened_store(path: &Path) {
    let mut store = Store::open_with_upgrade_notice(path, |_| panic!("compacted again")).unwrap();
    let root = ThreadId::new("root");
    let page = store
        .read_page(
            &root,
            None,
            ReplayPage {
                before: None,
                limit: 16,
                forward: true,
            },
        )
        .unwrap();
    assert_eq!(page.entries[1].event, ThreadEvent::Unknown);
    assert_eq!(page.entries[2].event, ThreadEvent::LogEntryUnreadable);
    assert_eq!(page.entries[2].time_ms, 10);
    assert_eq!(page.gaps[0].first, Seq(3));
    assert_eq!(page.gaps[0].last, Seq(3));
    assert_eq!(page.turn_open_after, Some(Seq(1)));
    assert_eq!(
        store
            .read_tool_review(&ThreadId::new("child"), Seq(2))
            .unwrap()
            .raw_input
            .unwrap()
            .len(),
        (8 << 20) - 512,
    );
    store.delete_subtree(&root, &Default::default()).unwrap();
    assert!(read_bodies(&store.connection, true).is_empty());
}

#[test]
fn interrupted_rebuild_exposes_only_the_old_or_new_store() {
    if let Some(path) = std::env::var_os(CHILD_PATH) {
        Store::open(path).unwrap();
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    for (step, expected_version) in [
        ("log-copied", 14),
        ("originals-copied", 14),
        ("tables-swapped", 14),
        ("migration-committed", CURRENT_VERSION),
        ("vacuum-committed", CURRENT_VERSION),
    ] {
        let path = directory.path().join(format!("{step}.sqlite"));
        previous_store(&path);
        let raw = Connection::open(&path).unwrap();
        let log = read_bodies(&raw, false);
        let originals = read_bodies(&raw, true);
        drop(raw);
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "schema::compact_tests::interrupted_rebuild_exposes_only_the_old_or_new_store",
            ])
            .env(CHILD_PATH, &path)
            .env(CHILD_STEP, step)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(73), "{step}: {output:?}");
        let raw = Connection::open(&path).unwrap();
        assert_eq!(version(&raw).unwrap(), expected_version, "{step}");
        assert_eq!(read_bodies(&raw, false), log, "{step}");
        assert_eq!(read_bodies(&raw, true), originals, "{step}");
        drop(raw);

        let store = Store::open(path).unwrap();
        assert_eq!(version(&store.connection).unwrap(), CURRENT_VERSION);
        assert_eq!(read_bodies(&store.connection, false), log);
        assert_eq!(read_bodies(&store.connection, true), originals);
    }
}

#[test]
fn bad_frames_remain_numbered_and_the_next_row_and_open_still_work() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    previous_store(&path);
    drop(Store::open(&path).unwrap());
    let raw = Connection::open(&path).unwrap();
    let mut bytes: Vec<u8> = raw
        .query_row(
            "SELECT event_json FROM thread_log WHERE thread_id = 'root' AND seq = 2",
            [],
            |row| row.get(0),
        )
        .unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    raw.execute(
        "UPDATE thread_log SET event_json = ?1 WHERE thread_id = 'root' AND seq = 2",
        [&bytes],
    )
    .unwrap();
    raw.execute_batch(
        "UPDATE thread_log SET decoded_bytes = 10485760 WHERE thread_id = 'root' AND seq = 4;
         UPDATE tool_payloads SET event_json = x'01' WHERE thread_id = 'child' AND seq = 2;
         INSERT INTO thread_log (thread_id, seq, time_ms, event_json)
           VALUES ('root', 5, 20, '{\"type\":\"message_chunk\",\"text\":\"After damage\"}');",
    )
    .unwrap();
    drop(raw);

    let store = Store::open(&path).unwrap();
    let root = ThreadId::new("root");
    for entries in [
        store.read_after(&root, None).unwrap(),
        store
            .read_page(
                &root,
                None,
                ReplayPage {
                    before: None,
                    limit: 16,
                    forward: true,
                },
            )
            .unwrap()
            .entries,
    ] {
        for (entry, seq) in entries[1..3].iter().zip([Seq(2), Seq(4)]) {
            assert_eq!(entry.seq, seq);
            assert_eq!(entry.event, ThreadEvent::LogEntryUnreadable);
        }
        assert_eq!(
            entries[3].event,
            ThreadEvent::MessageChunk {
                text: "After damage".into()
            }
        );
    }
    let original = store
        .read_tool_review(&ThreadId::new("child"), Seq(2))
        .unwrap();
    assert!(original.raw_input.is_none() && original.content.is_none());
}
