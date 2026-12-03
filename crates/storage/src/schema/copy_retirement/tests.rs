use std::fs;

use super::super::compact_tests::previous_store;
use super::super::upgrade_tests::open_on_later_start;
use super::*;
use crate::Store;

#[test]
fn a_kept_verdict_is_reused_until_either_database_changes() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("threads.sqlite");
    let saved = saved_path(&source);
    previous_store(&saved);
    let mut store = Store::open(&source).unwrap();

    let first = store.check_upgrade_copy().unwrap();
    assert!(first.stamp_to_save.is_some());
    assert_eq!(
        store.finish_upgrade_copy_retirement(first),
        Some(saved.clone())
    );
    assert!(sidecar(&saved, ".kept").is_file());
    drop(store);

    let mut store = Store::open(&source).unwrap();
    let cached = store.check_upgrade_copy().unwrap();
    assert!(cached.verified.is_none());
    assert!(cached.stamp_to_save.is_none());

    store
        .connection
        .execute("INSERT INTO used_thread_ids(id) VALUES ('new')", [])
        .unwrap();
    let changed_store = store.check_upgrade_copy().unwrap();
    assert!(changed_store.stamp_to_save.is_some());
    store.finish_upgrade_copy_retirement(changed_store);
    assert!(store.check_upgrade_copy().unwrap().stamp_to_save.is_none());

    let copy = fs::OpenOptions::new().write(true).open(&saved).unwrap();
    copy.set_len(copy.metadata().unwrap().len() / 2).unwrap();
    assert!(store.check_upgrade_copy().unwrap().stamp_to_save.is_some());
    assert!(saved.is_file());
}

#[test]
fn the_notice_explains_the_copy_and_when_it_can_be_removed() {
    let path = Path::new("/profile/threads.sqlite.before-upgrade");
    let text = notice(path);
    assert!(text.contains(&path.display().to_string()));
    assert!(text.contains("could not verify"));
    assert!(text.contains("delete the copy when you no longer need it"));
}

#[test]
fn a_copy_of_an_empty_install_retires_at_the_first_later_start() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("threads.sqlite");
    previous_store(&source);
    let old = Connection::open(&source).unwrap();
    old.execute_batch(
        "PRAGMA foreign_keys = OFF;
         DELETE FROM tool_payloads;
         DELETE FROM thread_log;
         DELETE FROM threads;
         DELETE FROM used_thread_ids;",
    )
    .unwrap();
    drop(old);
    drop(Store::open(&source).unwrap());
    let saved = saved_path(&source);
    assert!(saved.exists());

    open_on_later_start(&source);
    assert!(!saved.exists());
}
