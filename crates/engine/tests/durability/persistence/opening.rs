use std::fs;
use std::io::{BufRead, Write};
use std::process::{Command as Process, Stdio};

use super::*;
use avcode_engine::{DatabaseOpenError, DatabaseOpenFailure};

fn opening_kind(config: EngineConfig) -> DatabaseOpenFailure {
    let Err(error) = start(config) else {
        panic!("expected the database open to fail");
    };
    error
        .get_ref()
        .unwrap()
        .downcast_ref::<DatabaseOpenError>()
        .unwrap()
        .kind
}

#[tokio::test]
async fn a_second_engine_cannot_interrupt_the_owner() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let (owner, mut events) =
        start(config(&path).script("permission", permission_script())).unwrap();
    let (id, initial) = create(&owner, &mut events, 1, "permission", None).await;
    let (permission, prefix) = ask(&owner, &mut events, &id, initial).await;

    assert_eq!(
        opening_kind(config(&path)),
        DatabaseOpenFailure::AlreadyRunning
    );
    assert_eq!(
        Store::open(&path).unwrap().read_after(&id, None).unwrap(),
        prefix
    );
    let _ = owner.answer_fixture_permission(Command::AnswerPermission {
        reviewed_through: None,
        request: None,
        thread: id.clone(),
        id: permission,
        outcome: PermissionOutcome::Selected {
            option: PermissionOptionId::new("allow"),
        },
    });
    let mut expected = prefix;
    expected.extend(turn(&mut events, &id).await);
    assert_log(&expected, 1);
    drop(owner);
    let (reopened, mut events) = start(config(&path)).unwrap();
    assert_eq!(replay(&reopened, &mut events, &id, None).await, expected);
}

#[test]
fn a_dead_owner_releases_the_database() {
    const CHILD: &str = "AVCODE_TEST_DATABASE_OWNER";
    const TEST: &str = "persistence::opening::a_dead_owner_releases_the_database";
    if let Some(path) = std::env::var_os(CHILD) {
        let (_owner, _events) = start(config(Path::new(&path))).unwrap();
        let mut stdout = std::io::stdout();
        // In serial mode libtest prints the test name without a trailing newline.
        stdout.write_all(b"\nowner ready\n").unwrap();
        stdout.flush().unwrap();
        let mut signal = String::new();
        std::io::stdin().read_line(&mut signal).unwrap();
        std::process::exit(61);
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let mut child = Process::new(std::env::current_exe().unwrap())
        .args(["--exact", TEST, "--nocapture"])
        .env(CHILD, &path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let ready = std::io::BufReader::new(child.stdout.take().unwrap())
        .lines()
        .any(|line| line.unwrap() == "owner ready");
    assert!(ready);
    assert_eq!(
        opening_kind(config(&path)),
        DatabaseOpenFailure::AlreadyRunning
    );
    input.write_all(b"exit\n").unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(61));
    assert!(dir.path().join("threads.sqlite.lock").exists());
    assert!(start(config(&path)).is_ok());
}

#[test]
fn unavailable_databases_have_typed_failures_and_keep_their_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let damaged = dir.path().join("damaged.sqlite");
    let original = b"not a SQLite database";
    fs::write(&damaged, original).unwrap();
    assert_eq!(opening_kind(config(&damaged)), DatabaseOpenFailure::Damaged);
    assert_eq!(fs::read(&damaged).unwrap(), original);

    let incomplete = dir.path().join("missing-log.sqlite");
    drop(start(config(&incomplete)).unwrap());
    let raw = Connection::open(&incomplete).unwrap();
    raw.execute_batch("PRAGMA journal_mode=DELETE; DROP TABLE thread_log;")
        .unwrap();
    drop(raw);
    let before = fs::read(&incomplete).unwrap();
    assert_eq!(
        opening_kind(config(&incomplete)),
        DatabaseOpenFailure::Damaged
    );
    assert_eq!(fs::read(&incomplete).unwrap(), before);

    let path = dir.path().join("threads.sqlite");
    drop(start(config(&path)).unwrap());
    let lock = Connection::open(&path).unwrap();
    lock.execute_batch("PRAGMA journal_mode=DELETE; BEGIN EXCLUSIVE;")
        .unwrap();
    let before = fs::read(&path).unwrap();
    assert_eq!(opening_kind(config(&path)), DatabaseOpenFailure::Locked);
    assert_eq!(fs::read(&path).unwrap(), before);
    lock.execute_batch("ROLLBACK;").unwrap();
    assert!(start(config(&path)).is_ok());
    lock.pragma_update(None, "user_version", 100).unwrap();
    drop(lock);

    let before = fs::read(&path).unwrap();
    assert_eq!(
        opening_kind(config(&path)),
        DatabaseOpenFailure::NewerSchema {
            found: 100,
            supported: 20
        },
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    let unavailable = dir.path().join("missing").join("threads.sqlite");
    assert_eq!(
        opening_kind(config(&unavailable)),
        DatabaseOpenFailure::LocationUnavailable
    );
    assert!(!unavailable.exists());
}

#[cfg(unix)]
#[test]
fn aliases_cannot_open_a_second_writer() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let symlink_path = dir.path().join("symlink.sqlite");
    symlink("threads.sqlite", &symlink_path).unwrap();
    assert_eq!(
        opening_kind(config(&symlink_path)),
        DatabaseOpenFailure::LocationUnavailable
    );
    assert!(!path.exists());

    let (engine, _) = start(config(&path)).unwrap();
    assert_eq!(
        opening_kind(config(&symlink_path)),
        DatabaseOpenFailure::AlreadyRunning
    );
    let hardlink_path = dir.path().join("hardlink.sqlite");
    fs::hard_link(&path, &hardlink_path).unwrap();
    assert_eq!(
        opening_kind(config(&hardlink_path)),
        DatabaseOpenFailure::LocationUnavailable
    );
    drop(engine);
}

#[cfg(unix)]
#[test]
fn a_read_only_database_keeps_its_bytes() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    drop(start(config(&path)).unwrap());
    let raw = Connection::open(&path).unwrap();
    raw.execute_batch("PRAGMA journal_mode=DELETE").unwrap();
    drop(raw);
    let original = fs::read(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
    // A test process with elevated privileges can still write this file.
    if fs::OpenOptions::new().write(true).open(&path).is_err() {
        assert_eq!(
            opening_kind(config(&path)),
            DatabaseOpenFailure::LocationUnavailable
        );
    }
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn a_failed_restart_repair_keeps_the_upgrade_copy() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("threads.sqlite");
    let copy = folder.path().join("threads.sqlite.before-upgrade");
    let legacy = Connection::open(&path).unwrap();
    legacy
        .execute_batch(include_str!(
            "../../../../storage/src/schema/001_threads_and_logs.sql"
        ))
        .unwrap();
    legacy
        .execute_batch(
            r#"PRAGMA application_id = 0x41564344;
           PRAGMA user_version = 1;
           INSERT INTO threads (id, driver_json, title, created_at_ms, updated_at_ms)
           VALUES ('interrupted', '{"driver":"scripted","script":"tour"}', 'Interrupted', 1, 1);
           INSERT INTO thread_log VALUES
           ('interrupted', 1, 1, '{"type":"user_message","text":"Run this"}');"#,
        )
        .unwrap();
    // The upgraded store and the copy both describe the same unfinished turn.
    legacy
        .execute("VACUUM INTO ?1", [copy.to_str().unwrap()])
        .unwrap();
    drop(legacy);
    let store = Store::open(&path).unwrap();
    assert!(store.list_threads().unwrap()[0].projection.has_live_turn());
    drop(store);
    let raw = Connection::open(&path).unwrap();
    raw.execute_batch(
        "CREATE TRIGGER refuse_restart_repair BEFORE INSERT ON thread_log
         BEGIN SELECT RAISE(ABORT, 'refused restart repair'); END;",
    )
    .unwrap();
    drop(raw);

    repair_on_later_start(&path, false);
    assert!(
        copy.exists(),
        "a successful open followed by a failed load removed the copy"
    );
    Connection::open(&path)
        .unwrap()
        .execute_batch("DROP TRIGGER refuse_restart_repair;")
        .unwrap();
    repair_on_later_start(&path, true);
    let repaired = Store::open(&path)
        .unwrap()
        .read_after(&ThreadId::new("interrupted"), None)
        .unwrap();
    assert!(matches!(
        repaired.last().unwrap().event,
        ThreadEvent::TurnEnd {
            reason: StopReason::Interrupted,
            ..
        }
    ));
    assert!(!copy.exists());
}

#[test]
fn restart_repair_child() {
    if let Some(path) = std::env::var_os("AVCODE_TEST_RESTART_REPAIR_PATH") {
        let path = Path::new(&path);
        drop(Store::open(path).expect("the store opens before restart repair"));
        let start = start(config(path));
        if std::env::var("AVCODE_TEST_RESTART_REPAIR_SUCCEEDS").as_deref() == Ok("yes") {
            drop(start.unwrap());
        } else {
            let error = start.unwrap_err();
            assert!(
                error.to_string().contains("refused restart repair"),
                "{error}"
            );
        }
    }
}

fn repair_on_later_start(path: &Path, succeeds: bool) {
    let result = Process::new(std::env::current_exe().unwrap())
        .args(["--exact", "persistence::opening::restart_repair_child"])
        .env("AVCODE_TEST_RESTART_REPAIR_PATH", path)
        .env(
            "AVCODE_TEST_RESTART_REPAIR_SUCCEEDS",
            if succeeds { "yes" } else { "no" },
        )
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
}
