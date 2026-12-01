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
        migrate_transaction(&transaction).unwrap();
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
        migrate(&mut second).unwrap();
        assert_eq!(version(&second).unwrap(), CURRENT_VERSION);
    });
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    migrate_transaction(&transaction).unwrap();
    transaction.commit().unwrap();
    committed.send(()).unwrap();
    second.join().unwrap();
    let store = Store::open(&path).unwrap();
    assert_eq!(
        store.last_seq(&ThreadId::new("original")).unwrap(),
        Some(Seq(1))
    );
}
