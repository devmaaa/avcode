use std::fs;
use std::path::PathBuf;
use std::process::{self, Command};
use std::time::{Duration, Instant};

use avcode_events::{
    DriverSpec, PermissionMode, PermissionModeCause, Seq, ThreadEvent, ThreadId, ThreadInfo,
    ThreadLogEntry, ToolKind,
};
use avcode_storage::{StorageError, Store, ThreadRecord};
use rusqlite::{Connection, params};
use tempfile::tempdir;

fn thread_record(id: &str) -> ThreadRecord {
    ThreadRecord {
        info: ThreadInfo {
            id: ThreadId::new(id),
            parent: None,
            driver: DriverSpec::Scripted {
                script: "tour".into(),
            },
        },
        harness_session_id: None,
        title: "New thread".into(),
        model: Some("selected-model".into()),
        working_directory: Some("project".into()),
        permission_mode: Default::default(),
        created_at_ms: 1,
        updated_at_ms: 1,
        projection: Default::default(),
    }
}

fn entry(seq: u64) -> ThreadLogEntry {
    ThreadLogEntry {
        seq: Seq(seq),
        time_ms: seq + 10,
        event: ThreadEvent::MessageChunk {
            text: format!("Chunk {seq} of a streamed answer with a few words of markdown."),
        },
    }
}

#[test]
fn derives_a_saved_title_without_splitting_a_grapheme() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("titles.db");
    let mut store = Store::open(&path).unwrap();
    let prefix = "א".repeat(78);
    for (index, grapheme) in ["א\u{05b7}", "👩🏽‍💻"].into_iter().enumerate() {
        let thread = thread_record(&format!("title-{index}"));
        let id = &thread.info.id;
        store.create_thread(&thread).unwrap();
        store
            .append(
                id,
                &ThreadLogEntry {
                    seq: Seq(1),
                    time_ms: 2,
                    event: ThreadEvent::UserMessage {
                        text: format!("{prefix}{grapheme}אב"),
                    },
                },
            )
            .unwrap();
        assert_eq!(
            store.thread(id).unwrap().unwrap().title,
            format!("{prefix}…")
        );
    }
}

#[test]
fn reopens_thread_records_and_their_logs() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("threads.db");
    let mut parent = thread_record("parent");
    let mut child = thread_record("child");
    child.info.parent = Some(parent.info.id.clone());
    let mut store = Store::open(&path).unwrap();
    store.create_thread(&parent).unwrap();
    store.create_thread(&child).unwrap();
    let id = &child.info.id;
    assert_eq!(store.last_seq(id).unwrap(), None);
    assert!(store.read_after(id, None).unwrap().is_empty());
    store
        .set_harness_session_id(id, "harness-session", 4)
        .unwrap();
    store.set_title(id, "A title", 7).unwrap();
    store.append(id, &entry(1)).unwrap();
    store.append(id, &entry(2)).unwrap();
    store.set_title(&parent.info.id, "Parent", 8).unwrap();
    store.set_title(id, "A title", 6).unwrap();
    drop(store);

    let store = Store::open(&path).unwrap();
    child.harness_session_id = Some("harness-session".into());
    child.title = "A title".into();
    child.updated_at_ms = entry(2).time_ms;
    child.projection.activity_order = 2;
    parent.title = "Parent".into();
    parent.updated_at_ms = 8;
    parent.projection.activity_order = 1;
    assert_eq!(store.thread(id).unwrap(), Some(child.clone()));
    assert_eq!(store.last_seq(id).unwrap(), Some(Seq(2)));
    assert_eq!(
        store.read_after(id, None).unwrap(),
        vec![entry(1), entry(2)]
    );
    assert_eq!(store.read_after(id, Some(Seq(1))).unwrap(), vec![entry(2)]);
    assert!(
        store
            .read_after(id, Some(Seq(u64::MAX)))
            .unwrap()
            .is_empty()
    );
    assert_eq!(store.list_threads().unwrap(), vec![child, parent]);
}

#[test]
fn refuses_a_gap_or_a_repeat_and_keeps_the_next_number() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(dir.path().join("threads.db")).unwrap();
    let thread = thread_record("thread");
    let id = &thread.info.id;
    store.create_thread(&thread).unwrap();
    assert_sequence_mismatch(&store.append(id, &entry(0)), 1, 0);
    assert_sequence_mismatch(&store.append(id, &entry(2)), 1, 2);
    store.append(id, &entry(1)).unwrap();
    assert_sequence_mismatch(&store.append(id, &entry(1)), 2, 1);
    assert_sequence_mismatch(&store.append(id, &entry(3)), 2, 3);
    assert_eq!(store.last_seq(id).unwrap(), Some(Seq(1)));
    assert_eq!(
        store.thread(id).unwrap().unwrap().updated_at_ms,
        entry(1).time_ms
    );
    store.append(id, &entry(2)).unwrap();
    assert_eq!(
        store.read_after(id, None).unwrap(),
        vec![entry(1), entry(2)]
    );
}

fn assert_sequence_mismatch(result: &Result<(), StorageError>, expected: u64, actual: u64) {
    assert!(
        matches!(result, Err(StorageError::SequenceMismatch {
            expected: Seq(e), actual: Seq(a), ..
        }) if *e == expected && *a == actual),
        "{result:?}"
    );
}

#[test]
fn a_rejected_entry_rolls_back_the_whole_batch() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(dir.path().join("threads.db")).unwrap();
    let first = thread_record("first");
    let second = thread_record("second");
    store.create_thread(&first).unwrap();
    store.create_thread(&second).unwrap();
    let a = &first.info.id;
    let b = &second.info.id;
    let before = store.list_threads().unwrap();
    let batch = [(a, &entry(1)), (b, &entry(1)), (a, &entry(3))];
    assert!(matches!(store.append_batch(&batch),
        Err(StorageError::SequenceMismatch { thread, expected: Seq(2), actual: Seq(3) }) if &thread == a
    ));
    assert_eq!(store.last_seq(a).unwrap(), None);
    assert_eq!(store.last_seq(b).unwrap(), None);
    assert_eq!(store.list_threads().unwrap(), before);
    let batch = [(a, &entry(1)), (b, &entry(1)), (a, &entry(2))];
    store.append_batch(&batch).unwrap();
    assert_eq!(store.read_after(a, None).unwrap(), vec![entry(1), entry(2)]);
    assert_eq!(store.read_after(b, None).unwrap(), vec![entry(1)]);
}

#[test]
fn a_mode_entry_and_the_mode_index_are_committed_together() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(dir.path().join("threads.db")).unwrap();
    let thread = thread_record("thread");
    let id = &thread.info.id;
    let mode_entry = |seq, mode| ThreadLogEntry {
        event: ThreadEvent::PermissionModeChanged {
            requested: mode,
            effective: mode,
            cause: PermissionModeCause::Person,
        },
        ..entry(seq)
    };
    let initial = mode_entry(1, PermissionMode::AcceptEdits);
    assert_sequence_mismatch(
        &store.create_thread_with_entry(&thread, &mode_entry(2, PermissionMode::AcceptEdits)),
        1,
        2,
    );
    assert!(store.thread(id).unwrap().is_none());
    store.create_thread_with_entry(&thread, &initial).unwrap();
    assert_eq!(
        store.thread(id).unwrap().unwrap().permission_mode,
        PermissionMode::AcceptEdits
    );
    let narrowed = mode_entry(2, PermissionMode::ReadOnly);
    assert_sequence_mismatch(
        &store.append_batch(&[(id, &narrowed), (id, &entry(4))]),
        3,
        4,
    );
    assert_eq!(
        store.thread(id).unwrap().unwrap().permission_mode,
        PermissionMode::AcceptEdits
    );
    assert_eq!(
        store.read_after(id, None).unwrap(),
        std::slice::from_ref(&initial)
    );
    store.append(id, &narrowed).unwrap();
    assert_eq!(
        store.thread(id).unwrap().unwrap().permission_mode,
        PermissionMode::ReadOnly
    );
    assert_eq!(store.read_after(id, None).unwrap(), [initial, narrowed]);
}

#[test]
fn enforces_the_thread_tree() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(dir.path().join("threads.db")).unwrap();
    let mut child = thread_record("child");
    let id = &child.info.id;
    assert!(store.thread(id).unwrap().is_none());
    assert!(matches!(
        store.append(id, &entry(1)),
        Err(StorageError::ThreadNotFound(_))
    ));
    let mut parent = thread_record("parent");
    child.info.parent = Some(id.clone());
    assert!(matches!(
        store.create_thread(&child),
        Err(StorageError::InvalidParent(_))
    ));
    child.info.parent = Some(parent.info.id.clone());
    assert!(matches!(
        store.create_thread(&child),
        Err(StorageError::InvalidParent(_))
    ));
    store.create_thread(&parent).unwrap();
    store.create_thread(&child).unwrap();
    assert!(matches!(
        store.create_thread(&child),
        Err(StorageError::ThreadAlreadyExists(_))
    ));
    child.projection.activity_order = 2;
    parent.projection.activity_order = 1;
    assert_eq!(store.list_threads().unwrap(), vec![child, parent]);
}

#[test]
fn interrupted_write_leaves_committed_entries_replayable() {
    const CHILD_PATH: &str = "AVCODE_STORAGE_CRASH_TEST_DB";
    const INTERRUPTED: i32 = 73;
    if let Some(path) = std::env::var_os(CHILD_PATH) {
        let mut store = Store::open(PathBuf::from(&path)).unwrap();
        store.append(&ThreadId::new("thread"), &entry(2)).unwrap();
        let writer = Connection::open(PathBuf::from(path)).unwrap();
        writer.execute_batch(
            "PRAGMA cache_size = 4;
             BEGIN IMMEDIATE;
             INSERT INTO thread_log (thread_id, seq, time_ms, event_json)
                 VALUES ('thread', 3, 99, json_object('type', 'message_chunk', 'text', hex(zeroblob(262144))));
             UPDATE threads SET updated_at_ms = 99 WHERE id = 'thread';",
        ).unwrap();
        // Exit before either connection can close or roll back the pending write.
        process::exit(INTERRUPTED);
    }

    let dir = tempdir().unwrap();
    let path = dir.path().join("threads.db");
    let mut store = Store::open(&path).unwrap();
    let record = thread_record("thread");
    let id = &record.info.id;
    store.create_thread(&record).unwrap();
    store.append(id, &entry(1)).unwrap();
    drop(store);
    let result = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "interrupted_write_leaves_committed_entries_replayable",
            "--nocapture",
        ])
        .env(CHILD_PATH, &path)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(INTERRUPTED), "{result:?}");
    assert!(dir.path().join("threads.db-wal").is_file());
    let mut reopened = Store::open(&path).unwrap();
    assert_eq!(
        reopened.read_after(id, None).unwrap(),
        vec![entry(1), entry(2)]
    );
    assert_eq!(
        reopened.thread(id).unwrap().unwrap().updated_at_ms,
        entry(2).time_ms
    );
    assert_eq!(reopened.last_seq(id).unwrap(), Some(Seq(2)));
    reopened.append(id, &entry(3)).unwrap();
    assert_eq!(
        reopened.read_after(id, Some(Seq(2))).unwrap(),
        vec![entry(3)]
    );
}

#[test]
fn reports_a_locked_database_and_allows_retry() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("threads.db");
    let mut store = Store::open(&path).unwrap();
    let record = thread_record("thread");
    let id = &record.info.id;
    store.create_thread(&record).unwrap();
    let mut writer = Connection::open(&path).unwrap();
    let transaction = writer
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    assert!(matches!(
        store.append(id, &entry(1)),
        Err(StorageError::Locked(_))
    ));
    assert_eq!(store.last_seq(id).unwrap(), None);
    transaction.rollback().unwrap();
    store.append(id, &entry(1)).unwrap();
}

#[test]
fn reports_a_corrupt_file() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("threads.db");
    let contents = b"This is not a database.";
    fs::write(&path, contents).unwrap();
    assert!(matches!(Store::open(&path), Err(StorageError::Corrupt(_))));
    assert_eq!(fs::read(&path).unwrap(), contents);
}

#[test]
fn migrates_version_one_with_existing_thread_data() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("threads.db");
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch(include_str!("../src/schema/001_threads_and_logs.sql"))
        .unwrap();
    connection
        .execute_batch(
            r#"PRAGMA application_id = 0x41564344;
           PRAGMA user_version = 1;
           PRAGMA ignore_check_constraints = ON;
           INSERT INTO threads (id, driver_json, title, created_at_ms, updated_at_ms)
               VALUES ('thread', '{"driver":"claude"}', 'Existing thread', 10, 11),
                      ('pending', '{"driver":"claude"}', 'New thread', 10, 12);
           INSERT INTO thread_log (thread_id, seq, time_ms, event_json)
               VALUES ('thread', 1, 11, '{"type":"tool_call","id":"tool","title":"Read"}'),
                      ('pending', 1, 11, '{"type":"user_message","text":"A saved prompt"}'),
                      ('pending', 2, 12, '{malformed');"#,
        )
        .unwrap();
    drop(connection);

    let mut store = Store::open(&path).unwrap();
    let id = ThreadId::new("thread");
    let thread = store.thread(&id).unwrap().unwrap();
    assert_eq!(thread.title, "Existing thread");
    assert_eq!(thread.info.driver, DriverSpec::Claude);
    assert_eq!(thread.permission_mode, PermissionMode::Ask);
    assert!(matches!(&store.read_after(&id, None).unwrap()[0].event,
        ThreadEvent::ToolCall(call) if call.title == "Read" && call.kind == ToolKind::Other));
    // Older versions could stop after committing the first prompt and before
    // writing its title. The migration recovers the title from the log.
    let pending = ThreadId::new("pending");
    let summary = store.thread(&pending).unwrap().unwrap().summary();
    assert_eq!(summary.title, "A saved prompt");
    assert_eq!(summary.activity, avcode_events::ThreadActivity::Running);
    assert_eq!(
        store.read_after(&pending, None).unwrap()[1].event,
        ThreadEvent::LogEntryUnreadable
    );
    store.append(&id, &entry(2)).unwrap();
    let connection = Connection::open(&path).unwrap();
    let original: String = connection
        .query_row(
            "SELECT event_json FROM thread_log WHERE thread_id='pending' AND seq=2",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(original, "{malformed");
    let version: i32 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 20);
    assert_eq!(
        Store::open(&path).unwrap().last_seq(&id).unwrap(),
        Some(Seq(2))
    );
}

#[test]
fn rejects_newer_schema_and_an_unrelated_database_without_modifying_them() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("threads.db");
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch(
            "PRAGMA application_id = 0x41564344; PRAGMA user_version = 99;
         CREATE TABLE future_data (value TEXT);",
        )
        .unwrap();
    drop(connection);
    let before = fs::read(&path).unwrap();
    assert!(matches!(
        Store::open(&path),
        Err(StorageError::NewerSchema {
            found: 99,
            supported: 20
        })
    ));
    assert_eq!(fs::read(&path).unwrap(), before);

    let unrelated = dir.path().join("other.db");
    let connection = Connection::open(&unrelated).unwrap();
    connection
        .execute_batch("PRAGMA user_version = 999; CREATE TABLE unrelated (value TEXT);")
        .unwrap();
    drop(connection);
    let before = fs::read(&unrelated).unwrap();
    assert!(matches!(
        Store::open(&unrelated),
        Err(StorageError::WrongDatabase)
    ));
    assert_eq!(fs::read(&unrelated).unwrap(), before);
}

#[test]
fn replays_past_an_unknown_event_and_preserves_its_json() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("threads.db");
    let mut store = Store::open(&path).unwrap();
    let record = thread_record("thread");
    let id = &record.info.id;
    store.create_thread(&record).unwrap();
    let connection = Connection::open(&path).unwrap();
    let unknown = r#"{ "type": "future_event", "payload": [true, 9007199254740993] }"#;
    let extended = r#"{"type":"message_chunk","text":"hello","extra_field":{"present":true}}"#;
    for (seq, json) in [(1, unknown), (2, extended)] {
        connection.execute(
            "INSERT INTO thread_log (thread_id, seq, time_ms, event_json) VALUES (?1, ?2, 0, ?3)",
            params![id.as_str(), seq, json],
        ).unwrap();
    }
    let entries = store.read_after(id, None).unwrap();
    assert_eq!(entries[0].seq, Seq(1));
    assert_eq!(entries[0].event, ThreadEvent::Unknown);
    assert_eq!(
        entries[1].event,
        ThreadEvent::MessageChunk {
            text: "hello".into()
        }
    );
    store.append(id, &entry(3)).unwrap();
    for (seq, original) in [(1, unknown), (2, extended)] {
        let stored: String = connection
            .query_row(
                "SELECT event_json FROM thread_log WHERE thread_id = ?1 AND seq = ?2",
                params![id.as_str(), seq],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored, original);
    }
}

#[test]
#[ignore = "measures durable appends on the local filesystem"]
#[allow(clippy::print_stdout)]
fn appends_and_reads_a_hundred_thousand_entries() {
    const ENTRIES: u64 = 100_000;
    const BATCH: u64 = 64;
    const SINGLE_APPENDS: u64 = 250;
    let dir = tempdir().unwrap();
    let path = dir.path().join("threads.db");
    let mut store = Store::open(&path).unwrap();
    let record = thread_record("thread");
    let id = &record.info.id;
    store.create_thread(&record).unwrap();
    let single = thread_record("single");
    store.create_thread(&single).unwrap();
    let (single_time, single_p99) = measure_appends(1..=SINGLE_APPENDS, |seq| {
        store.append(&single.info.id, &entry(seq)).unwrap();
    });

    let (batch_time, batch_p99) = measure_appends((1..=ENTRIES).step_by(BATCH as usize), |first| {
        let entries: Vec<_> = (first..=(first + BATCH - 1).min(ENTRIES))
            .map(entry)
            .collect();
        let batch: Vec<_> = entries.iter().map(|entry| (id, entry)).collect();
        store.append_batch(&batch).unwrap();
    });
    drop(store);
    let store = Store::open(&path).unwrap();
    let start = Instant::now();
    let entries = store.read_after(id, None).unwrap();
    let replay = start.elapsed();
    assert_eq!(store.last_seq(id).unwrap(), Some(Seq(ENTRIES)));
    assert_eq!(entries.len() as u64, ENTRIES);
    for (actual, seq) in entries.iter().zip(1..=ENTRIES) {
        assert_eq!(*actual, entry(seq));
    }
    println!("{SINGLE_APPENDS} single appends: {single_time:.3?}, commit p99 {single_p99:.3?}");
    println!(
        "{ENTRIES} entries in batches of {BATCH}: append {batch_time:.3?}, batch p99 {batch_p99:.3?}, replay {replay:.3?}"
    );
}

fn measure_appends(
    starts: impl Iterator<Item = u64>,
    mut append: impl FnMut(u64),
) -> (Duration, Duration) {
    let mut latencies = Vec::new();
    let start = Instant::now();
    for first in starts {
        let start = Instant::now();
        append(first);
        latencies.push(start.elapsed());
    }
    let elapsed = start.elapsed();
    latencies.sort_unstable();
    let p99 = latencies[(latencies.len() * 99).div_ceil(100) - 1];
    (elapsed, p99)
}

#[path = "store/replay.rs"]
mod replay;

#[test]
fn migration_sixteen_keeps_earlier_tool_events_unchanged() {
    use avcode_events::{
        TerminalPatch, ToolCall, ToolCallContent, ToolCallId, ToolCallUpdate, ToolKind,
    };

    let directory = tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let mut store = Store::open(&path).unwrap();
    let thread = ThreadId::new("saved-edit");
    store.create_thread(&thread_record("saved-edit")).unwrap();
    let mut edit = ToolCall::new(ToolCallId::new("edit"), "Edit files", ToolKind::Edit);
    edit.content.push(ToolCallContent::Text {
        text: "Earlier evidence".into(),
    });
    edit.raw_input = Some(r#"{"patch":"original unicode 🦀"}"#.into());
    let command = ToolCallId::new("command");
    let mut patch = ToolCallUpdate::new(command.clone());
    patch.terminal_patch = Some(Box::new(TerminalPatch {
        retain_bytes: 0,
        text: "Legacy terminal progress".into(),
    }));
    let entries: Vec<_> = [
        ThreadEvent::ToolCall(edit),
        ThreadEvent::ToolCall(ToolCall::new(command, "Run command", ToolKind::Execute)),
        ThreadEvent::ToolCallUpdate(patch),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, event)| ThreadLogEntry {
        seq: Seq(index as u64 + 1),
        time_ms: index as u64 + 8,
        event,
    })
    .collect();
    store
        .append_batch(
            &entries
                .iter()
                .map(|entry| (&thread, entry))
                .collect::<Vec<_>>(),
        )
        .unwrap();
    drop(store);
    let old = Connection::open(&path).unwrap();
    old.execute_batch(concat!(
        include_str!("rewind_control.sql"),
        "DROP TABLE oversized_native_entries;
         DROP TABLE native_restart_work;
         DROP TABLE terminal_checkpoints;
         ALTER TABLE used_thread_ids DROP COLUMN deleted_through_seq;
         PRAGMA user_version = 15;"
    ))
    .unwrap();
    let saved_frames = |connection: &Connection| {
        let mut query = connection.prepare(
            "SELECT CAST(event_json AS BLOB), codec, decoded_bytes FROM thread_log ORDER BY seq",
        ).unwrap();
        query
            .query_map([], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                ))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    let before = saved_frames(&old);
    drop(old);
    let upgraded = Store::open(&path).unwrap();
    assert_eq!(upgraded.read_after(&thread, None).unwrap(), entries);
    assert!(upgraded.terminal_checkpoints(&thread).unwrap().is_empty());
    let raw = Connection::open(&path).unwrap();
    assert_eq!(saved_frames(&raw), before);
}

#[test]
fn migration_seventeen_keeps_used_ids_and_records_the_log_position_of_new_deletions() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("threads.db");
    let mut store = Store::open(&path).unwrap();
    let record = thread_record("ongoing");
    store.create_thread(&record).unwrap();
    store.append(&record.info.id, &entry(1)).unwrap();
    drop(store);
    let old = Connection::open(&path).unwrap();
    old.execute_batch(concat!(
        include_str!("rewind_control.sql"),
        "DROP TABLE oversized_native_entries;
         DROP TABLE native_restart_work;
         ALTER TABLE used_thread_ids DROP COLUMN deleted_through_seq;
         INSERT INTO used_thread_ids VALUES ('deleted-in-v16');
         PRAGMA user_version = 16;"
    ))
    .unwrap();
    drop(old);

    let mut upgraded = Store::open(&path).unwrap();
    let old_id = ThreadId::new("deleted-in-v16");
    assert!(upgraded.used_thread_id(&old_id).unwrap());
    assert_eq!(
        upgraded.read_after(&record.info.id, None).unwrap(),
        vec![entry(1)]
    );
    upgraded
        .delete_subtree(&record.info.id, &Default::default())
        .unwrap();

    let raw = Connection::open(&path).unwrap();
    let deleted_through = |id: &ThreadId| {
        raw.query_row(
            "SELECT deleted_through_seq FROM used_thread_ids WHERE id = ?1",
            [id.as_str()],
            |row| row.get::<_, Option<i64>>(0),
        )
        .unwrap()
    };
    assert_eq!(deleted_through(&old_id), None);
    assert_eq!(deleted_through(&record.info.id), Some(1));
}
