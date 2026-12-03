use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};

use avcode_events::{ReplayPage, Seq, ThreadEvent, ThreadId};
use rusqlite::Connection;

use super::{
    CURRENT_VERSION,
    compact_tests::{previous_store, read_bodies},
    compaction, copy_contents, version,
};
use crate::{StorageError, Store};

fn copy_path(path: &Path) -> std::path::PathBuf {
    path.with_file_name("threads.sqlite.before-upgrade")
}

#[test]
fn upgrade_keeps_the_old_store_until_a_later_successful_load() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    previous_store(&path);
    let copy = copy_path(&path);
    // Leave this committed event in WAL while the upgrade opens.
    let old = Connection::open(&path).unwrap();
    old.execute(
        r#"INSERT INTO thread_log VALUES ('root', 6, 3, '{"type":"message_chunk","text":"WAL"}')"#,
        [],
    )
    .unwrap();
    let mut notice = None;
    let upgraded =
        Store::open_with_upgrade_notice(&path, |path| notice = path.map(Path::to_owned)).unwrap();
    assert_eq!(notice.as_deref(), Some(copy.as_path()));
    assert!(copy.exists(), "no pre-upgrade copy at {}", copy.display());
    let saved = Connection::open(&copy).unwrap();
    assert_eq!(version(&saved).unwrap(), 14);
    super::check_integrity(&saved).unwrap();
    for originals in [true, false] {
        assert_eq!(
            read_bodies(&upgraded.connection, originals),
            read_bodies(&saved, originals)
        );
    }
    drop(old);
    assert_eq!(version(&upgraded.connection).unwrap(), CURRENT_VERSION);
    drop(upgraded);
    drop(saved);

    let damaged = Connection::open(&path).unwrap();
    damaged.pragma_update(None, "foreign_keys", false).unwrap();
    damaged.execute(
        "INSERT INTO thread_log (thread_id, seq, time_ms, event_json) VALUES ('missing', 1, 1, '{}')",
        [],
    ).unwrap();
    assert!(matches!(
        Store::open(&path),
        Err(StorageError::IntegrityCheck)
    ));
    assert!(copy.exists(), "a failed later open retired the old store");
    damaged
        .execute("DELETE FROM thread_log WHERE thread_id = 'missing'", [])
        .unwrap();
    drop(damaged);
    open_on_later_start(&path);
    assert!(!copy.exists());
}

#[test]
fn upgrade_reports_broken_links_as_damage() {
    let directory = tempfile::tempdir().unwrap();
    for sql in [
        "INSERT INTO thread_log VALUES ('missing', 1, 1, '{}')",
        "INSERT INTO tool_payloads VALUES ('root', 7, '{}')",
    ] {
        let path = directory.path().join("threads.sqlite");
        previous_store(&path);
        let old = Connection::open(&path).unwrap();
        old.pragma_update(None, "foreign_keys", false).unwrap();
        old.execute(sql, []).unwrap();
        drop(old);
        let opened = Store::open(&path);
        assert!(
            matches!(opened, Err(StorageError::IntegrityCheck)),
            "{opened:?}"
        );
        assert_eq!(version(&Connection::open(&path).unwrap()).unwrap(), 14);
        assert!(!copy_path(&path).exists());
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn an_invalid_original_reads_as_missing() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    previous_store(&path);
    let store = Store::open(&path).unwrap();
    let malformed = format!("{{broken{}", "x".repeat(512));
    let frame = crate::schema::frame_tests::frame(&malformed);
    store
        .connection
        .execute(
            "UPDATE tool_payloads SET event_json = ?1, codec = 1, decoded_bytes = ?2",
            rusqlite::params![frame, malformed.len() as i64],
        )
        .unwrap();
    let id = ThreadId::new("child");
    let result = store.read_tool_review(&id, Seq(2)).unwrap();
    assert!(result.content.is_none() && result.raw_input.is_none());
    assert!(store.read_tool_content(&id, Seq(2)).unwrap().is_none());
    let mut call = avcode_events::ToolCall::new(
        avcode_events::ToolCallId::new("review"),
        "Review",
        avcode_events::ToolKind::Execute,
    );
    call.payload.raw_input_at = Some(Seq(2));
    let entry = avcode_events::ThreadLogEntry {
        seq: Seq(2),
        time_ms: 4,
        event: ThreadEvent::ToolCall(call),
    };
    assert!(crate::permission_original_required(&entry));
    assert!(!store.permission_original_matches(&id, &entry).unwrap());
}

#[test]
#[ignore = "generate and measure the legacy upgrade separately"]
fn upgrade_memory_probe() {
    let path = std::env::var_os("AVCODE_UPGRADE_PROBE_PATH").unwrap();
    if std::env::var_os("AVCODE_UPGRADE_PROBE_SEED").is_some() {
        previous_store(Path::new(&path));
        let old = Connection::open(path).unwrap();
        old.execute_batch(
            "INSERT INTO thread_log VALUES ('root', 9, 19,
              '{\"type\":\"message_chunk\",\"text\":\"' || hex(zeroblob(41943040)) || '\"}')",
        )
        .unwrap();
    } else {
        drop(Store::open(path).unwrap());
    }
}

pub(super) fn interrupt_copy(step: &str) -> Result<(), StorageError> {
    if std::env::var("AVCODE_TEST_UPGRADE_STEP").as_deref() != Ok(step) {
        return Ok(());
    }
    if std::env::var_os("AVCODE_TEST_UPGRADE_KILL").is_some() {
        // Serial libtest output leaves the test name on the current line.
        std::io::Write::write_all(&mut std::io::stdout(), b"\nready for kill\n").unwrap();
        std::io::Write::flush(&mut std::io::stdout()).unwrap();
        loop {
            std::thread::park();
        }
    }
    Err(std::io::Error::other("injected copy failure").into())
}

#[test]
fn failed_full_rebuild_reclaims_its_wal_and_retries() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    previous_store(&path);
    let mut connection = Connection::open(&path).unwrap();
    connection.execute_batch(
        r#"PRAGMA foreign_keys = ON; PRAGMA cache_size = 16;
         WITH RECURSIVE entries(seq) AS (SELECT 100 UNION ALL SELECT seq + 1 FROM entries WHERE seq < 1500)
         INSERT INTO thread_log
         SELECT 'root', seq, seq * 3,
               '{"type":"message_chunk","text":"' || hex(randomblob(1500)) || '"}'
         FROM entries;"#,
    ).unwrap();
    let before = read_bodies(&connection, false);
    let pages: i64 = connection
        .pragma_query_value(None, "page_count", |row| row.get(0))
        .unwrap();
    connection
        .pragma_update(None, "max_page_count", pages + 180)
        .unwrap();
    let error = super::open(&mut connection, &path, |_| {}).unwrap_err();
    assert!(matches!(error, StorageError::Full(_)), "{error:?}");
    assert!(error.additional_space_to_open().unwrap() > 0);
    let wal = path.with_file_name("threads.sqlite-wal");
    assert_eq!(
        wal.metadata().unwrap().len(),
        0,
        "wal retained the failed rebuild"
    );
    assert_eq!(version(&connection).unwrap(), 14);
    assert_eq!(read_bodies(&connection, false), before);
    assert!(copy_path(&path).exists());
    drop(connection);
    let store = Store::open(&path).unwrap();
    assert_eq!(read_bodies(&store.connection, false), before);
}

#[test]
fn existing_previous_store_is_never_overwritten() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let saved = copy_path(&path);
    previous_store(&path);
    previous_store(&saved);
    let old = Connection::open(&path).unwrap();
    old.execute("UPDATE threads SET title = 'Edited after failed start'", [])
        .unwrap();
    drop(old);
    let before = std::fs::read(&saved).unwrap();
    let error = Store::open(&path).unwrap_err();
    assert!(matches!(error, StorageError::UpgradeCopyConflict(copy) if copy == saved));
    assert_eq!(std::fs::read(saved).unwrap(), before);
    assert_eq!(version(&Connection::open(path).unwrap()).unwrap(), 14);
}

#[test]
fn low_space_leaves_the_previous_store_unchanged() {
    const PROBE: &str = "AVCODE_TEST_UPGRADE_LOW_SPACE";
    if let Some(path) = std::env::var_os(PROBE) {
        let path = Path::new(&path);
        let error = Store::open(path).unwrap_err();
        let required = compaction::database_bytes(&Connection::open(path).unwrap()).unwrap() * 2
            + super::STARTUP_SPACE_MARGIN;
        assert_eq!(error.additional_space_to_open(), Some(required - 1024));
        assert!(!copy_path(path).exists());
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    previous_store(&path);
    let before = std::fs::read(&path).unwrap();
    let child = child_test("low_space_leaves_the_previous_store_unchanged")
        .env(PROBE, &path)
        .env("AVCODE_TEST_UPGRADE_AVAILABLE", "1024")
        .output()
        .unwrap();
    assert!(child.status.success(), "{child:?}");
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn copy_interruption_leaves_only_a_verified_previous_store() {
    const PROBE: &str = "AVCODE_TEST_UPGRADE_COPY";
    if let Some(path) = std::env::var_os(PROBE) {
        let result = Store::open(path);
        if std::env::var_os("AVCODE_TEST_UPGRADE_STEP").is_some() {
            assert!(matches!(result, Err(StorageError::Io(_))), "{result:?}");
        } else {
            result.unwrap();
        }
        return;
    }
    let steps = [
        "checkpointed",
        "before-copy",
        "copy-file-created",
        "copy-written",
        "copy-synced",
        "copy-checked",
        "copy-renamed",
        "directory-synced",
    ];
    let directory = tempfile::tempdir().unwrap();
    for kill in [false, true] {
        for (index, step) in steps.iter().enumerate() {
            let case = directory.path().join(format!("{kill}-{step}"));
            std::fs::create_dir(&case).unwrap();
            let path = case.join("threads.sqlite");
            previous_store(&path);
            let mut command = child_test("copy_interruption_leaves_only_a_verified_previous_store");
            command
                .env(PROBE, &path)
                .env("AVCODE_TEST_UPGRADE_STEP", step);
            if index == 2 || index % 2 == 1 {
                command.env("AVCODE_TEST_UPGRADE_VACUUM", "1");
            }
            if kill {
                kill_at_checkpoint(&mut command);
            } else {
                let child = command.output().unwrap();
                assert!(child.status.success(), "{step}: {child:?}");
            }
            check_interrupted_copy(&path, index >= 6);
        }
    }
}

fn child_test(test: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args([
        "--exact",
        &format!("schema::upgrade_tests::{test}"),
        "--nocapture",
    ]);
    command
}

fn kill_at_checkpoint(command: &mut Command) {
    let mut child = command
        .env("AVCODE_TEST_UPGRADE_KILL", "1")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let output = BufReader::new(child.stdout.take().unwrap());
    let ready = output
        .lines()
        .map(Result::unwrap)
        .any(|line| line == "ready for kill");
    assert!(ready, "child exited before reaching the checkpoint");
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
}

fn check_interrupted_copy(path: &Path, published: bool) {
    let saved = copy_path(path);
    let source = Connection::open(path).unwrap();
    super::check_integrity(&source).unwrap();
    assert_eq!(version(&source).unwrap(), 14);
    assert_eq!(saved.exists(), published);
    if published {
        let copy = Connection::open(&saved).unwrap();
        super::check_integrity(&copy).unwrap();
        assert_eq!(version(&copy).unwrap(), 14);
        assert!(copy_contents::same(&source, &copy).unwrap());
    }
    drop(source);
    let store = Store::open(path).unwrap();
    assert_eq!(version(&store.connection).unwrap(), CURRENT_VERSION);
    assert!(saved.exists());
    assert!(
        !path
            .with_file_name("threads.sqlite.before-upgrade.tmp")
            .exists()
    );
}

#[test]
fn oversized_legacy_rows_retain_their_bytes_and_turn_boundaries() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    previous_store(&path);
    let old = Connection::open(&path).unwrap();
    let text = "é".repeat(5 << 20);
    let start = serde_json::to_string(&ThreadEvent::UserMessage { text }).unwrap();
    old.execute(
        "INSERT INTO thread_log VALUES ('root', 5, 31, ?1)",
        [&start],
    )
    .unwrap();
    old.execute("UPDATE tool_payloads SET event_json = ?1", [&start])
        .unwrap();
    drop(old);
    let store = Store::open(&path).unwrap();
    let root = ThreadId::new("root");
    let page = store
        .read_page(
            &root,
            None,
            ReplayPage {
                before: None,
                limit: 8,
                forward: false,
            },
        )
        .unwrap();
    assert_eq!(page.turn_open_after, Some(Seq(5)));
    let entry = page.entries.last().unwrap();
    assert_eq!(entry.time_ms, 31);
    assert_eq!(
        entry.event,
        ThreadEvent::LogEntryTooLarge {
            original_bytes: start.len() as u64
        }
    );
    for sql in [
        "SELECT event_json FROM thread_log WHERE thread_id = 'root' AND seq = 5",
        "SELECT event_json FROM tool_payloads WHERE thread_id = 'child' AND seq = 2",
    ] {
        let bytes: Vec<u8> = store
            .connection
            .query_row(sql, [], |row| row.get(0))
            .unwrap();
        assert_eq!(bytes, start.as_bytes());
    }
}

#[test]
fn an_unrelated_store_keeps_the_copy_after_a_later_start() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    previous_store(&path);
    let copy = copy_path(&path);
    let old_threads = |path: &Path| {
        Connection::open(path)
            .unwrap()
            .query_row("SELECT count(*) FROM threads", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap()
    };
    assert_eq!(old_threads(&path), 2);
    drop(Store::open(&path).unwrap());
    assert!(copy.exists());

    let aside = directory.path().join("aside");
    std::fs::create_dir(&aside).unwrap();
    for suffix in ["", "-wal", "-shm"] {
        let name = format!("threads.sqlite{suffix}");
        let from = directory.path().join(&name);
        if from.exists() {
            std::fs::rename(&from, aside.join(&name)).unwrap();
        }
    }
    let mut unrelated = Store::open(&path).unwrap();
    let decision = unrelated.check_upgrade_copy().unwrap();
    assert_eq!(
        unrelated.finish_upgrade_copy_retirement(decision),
        Some(copy.clone())
    );
    drop(unrelated);
    assert_eq!(old_threads(&path), 0);
    open_on_later_start(&path);
    assert!(copy.exists(), "an unrelated store removed the upgrade copy");
    assert_eq!(old_threads(&copy), 2);
}

#[test]
fn retry_in_the_same_process_keeps_the_upgrade_copy() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    previous_store(&path);
    finish_load(&path);
    let copy = copy_path(&path);
    assert!(copy.exists());
    finish_load(&path);
    assert!(copy.exists(), "Try again removed the upgrade copy");
}

const LATER_OPEN: &str = "AVCODE_TEST_UPGRADE_LATER_OPEN";

#[test]
fn later_start_child() {
    if let Some(path) = std::env::var_os(LATER_OPEN) {
        finish_load(Path::new(&path));
    }
}

fn finish_load(path: &Path) {
    let mut store = Store::open(path).unwrap();
    store.list_threads().unwrap();
    if let Some(retirement) = store.check_upgrade_copy() {
        store.finish_upgrade_copy_retirement(retirement);
    }
}

pub(super) fn open_on_later_start(path: &Path) {
    let result = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "schema::upgrade_tests::later_start_child"])
        .env(LATER_OPEN, path)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
}

#[test]
fn a_deleted_thread_must_have_reached_the_saved_log_position() {
    for truncate in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("threads.sqlite");
        previous_store(&path);
        let mut store = Store::open(&path).unwrap();
        if truncate {
            store
                .connection
                .execute(
                    "DELETE FROM thread_log WHERE thread_id = 'child' AND seq = 4",
                    [],
                )
                .unwrap();
        }
        let child = ThreadId::new("child");
        store.delete_subtree(&child, &Default::default()).unwrap();
        assert!(store.used_thread_id(&child).unwrap());
        drop(store);
        open_on_later_start(&path);
        assert_eq!(copy_path(&path).exists(), truncate);
    }
}

#[test]
fn a_store_behind_the_copy_cannot_use_restart_repair_to_catch_up() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    previous_store(&path);
    let result = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "schema::upgrade_tests::later_start_child"])
        .env(LATER_OPEN, &path)
        .status()
        .unwrap();
    assert!(result.success());
    let mut store = Store::open(&path).unwrap();
    store
        .connection
        .execute(
            "DELETE FROM thread_log WHERE thread_id = 'root' AND seq = 4",
            [],
        )
        .unwrap();
    let decision = store.check_upgrade_copy().unwrap();
    store
        .connection
        .execute(
            "INSERT INTO thread_log (thread_id, seq, time_ms, event_json)
         VALUES ('root', 4, 10, '{\"type\":\"turn_end\",\"reason\":\"interrupted\"}')",
            [],
        )
        .unwrap();
    assert_eq!(
        store.finish_upgrade_copy_retirement(decision),
        Some(copy_path(&path))
    );
    drop(store);
    open_on_later_start(&path);
    assert!(copy_path(&path).exists());
}
