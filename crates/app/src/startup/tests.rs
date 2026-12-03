use std::fs;

use avcode_events::HarnessSet;
use rusqlite::Connection;

use super::{Failed, Failure, data, open, open_with_upgrade_notice};

#[test]
fn damaged_and_newer_databases_keep_their_original_bytes() {
    let damaged = tempfile::tempdir().unwrap();
    let database = data::database_path(damaged.path());
    let original = b"this is a damaged thread database";
    fs::write(&database, original).unwrap();
    let error = open(damaged.path(), HarnessSet::NONE).err().unwrap();
    assert_eq!(error, Failure::Damaged);
    assert_eq!(fs::read(&database).unwrap(), original);

    let newer = tempfile::tempdir().unwrap();
    drop(open(newer.path(), HarnessSet::NONE).ok().unwrap());
    let database = data::database_path(newer.path());
    let connection = Connection::open(&database).unwrap();
    connection.pragma_update(None, "user_version", 999).unwrap();
    drop(connection);
    let original = fs::read(&database).unwrap();
    let error = open(newer.path(), HarnessSet::NONE).err().unwrap();
    assert_eq!(error, Failure::Newer);
    assert_eq!(fs::read(&database).unwrap(), original);
}

#[test]
fn a_locked_database_can_be_retried_after_the_lock_is_released() {
    let directory = tempfile::tempdir().unwrap();
    let database = data::database_path(directory.path());
    drop(open(directory.path(), HarnessSet::NONE).ok().unwrap());
    let connection = Connection::open(&database).unwrap();
    connection
        .execute_batch("PRAGMA journal_mode = DELETE; BEGIN EXCLUSIVE;")
        .unwrap();
    let original = fs::read(&database).unwrap();
    assert_eq!(
        open(directory.path(), HarnessSet::NONE).err(),
        Some(Failure::Locked)
    );
    assert_eq!(fs::read(&database).unwrap(), original);
    connection.execute_batch("ROLLBACK;").unwrap();
    drop(connection);
    assert!(open(directory.path(), HarnessSet::NONE).is_ok());
}

#[test]
fn another_avcode_engine_leaves_the_database_untouched_and_retryable() {
    let directory = tempfile::tempdir().unwrap();
    let database = data::database_path(directory.path());
    let first = open(directory.path(), HarnessSet::NONE).ok().unwrap();
    let original = fs::read(&database).unwrap();
    assert_eq!(
        open(directory.path(), HarnessSet::NONE).err(),
        Some(Failure::AlreadyOpen)
    );
    assert_eq!(fs::read(database).unwrap(), original);
    drop(first);
    assert!(open(directory.path(), HarnessSet::NONE).is_ok());
}

#[test]
fn a_file_in_place_of_the_data_folder_is_left_untouched() {
    let directory = tempfile::tempdir().unwrap();
    let blocked = directory.path().join("app-data");
    fs::write(&blocked, b"existing file").unwrap();
    assert_eq!(
        open(&blocked, HarnessSet::NONE).err(),
        Some(Failure::Unavailable)
    );
    assert_eq!(fs::read(blocked).unwrap(), b"existing file");
}

#[test]
fn unreadable_preferences_and_drafts_do_not_block_launch() {
    let directory = tempfile::tempdir().unwrap();
    let preferences = directory.path().join("preferences");
    let drafts = directory.path().join("drafts");
    fs::write(&preferences, b"avcode preferences 77\nwidth\t").unwrap();
    fs::write(&drafts, [0xff, 0x00]).unwrap();
    assert!(open(directory.path(), HarnessSet::NONE).is_ok());
    assert_eq!(
        fs::read(preferences).unwrap(),
        b"avcode preferences 77\nwidth\t"
    );
    assert_eq!(fs::read(drafts).unwrap(), [0xff, 0x00]);
}

#[test]
fn a_second_app_cannot_create_or_migrate_drafts() -> std::io::Result<()> {
    let directory = tempfile::tempdir()?;
    let database = data::database_path(directory.path());
    let legacy = directory.path().join("drafts");
    fs::write(legacy, "avcode drafts 1\n61\t6f6e65\n")?;
    let (engine, _) =
        avcode_engine::start(avcode_engine::EngineConfig::default().database_path(database))?;
    assert_eq!(
        open(directory.path(), HarnessSet::NONE).err(),
        Some(Failure::AlreadyOpen)
    );
    assert!(!directory.path().join("drafts.sqlite3").exists());
    drop(engine);
    assert!(open(directory.path(), HarnessSet::NONE).is_ok());
    Ok(())
}

#[test]
fn a_full_disk_names_the_space_to_free_and_retry() {
    let error: std::io::Error = std::io::ErrorKind::StorageFull.into();
    let failure = Failure::from_io(&error);
    assert_eq!(
        failure,
        Failure::DiskFull {
            additional_bytes: 64 << 20
        }
    );
    let (title, detail) = failure.words();
    assert_eq!(title, "Your threads need more disk space");
    assert_eq!(
        detail.as_ref(),
        "Free at least 64 MiB on this disk, then try again."
    );
}

#[test]
fn the_copy_location_is_named_on_recoverable_startup_failures() {
    let directory = tempfile::tempdir().unwrap();
    let canonical = directory.path().canonicalize().unwrap();
    let path = data::database_path(&canonical).with_extension("sqlite3.before-upgrade");
    fs::write(&path, b"saved copy").unwrap();
    fs::write(data::database_path(directory.path()), b"damaged").unwrap();
    let failure = open_with_upgrade_notice(directory.path(), HarnessSet::NONE, None)
        .err()
        .unwrap();
    assert_eq!(failure.reason, Failure::Damaged);
    assert_eq!(failure.copy.as_deref(), Some(path.as_path()));
    for failure in [
        Failure::Damaged,
        Failure::Unavailable,
        Failure::DiskFull {
            additional_bytes: 1,
        },
    ] {
        let failed = Failed::in_directory(failure, directory.path());
        let detail = failed.copy_detail().unwrap();
        assert!(detail.contains(&path.display().to_string()));
        assert!(detail.contains("Keep it until avcode opens normally."));
    }
    assert!(
        Failed::in_directory(Failure::Locked, directory.path())
            .copy_detail()
            .is_none()
    );
    fs::remove_file(path).unwrap();
    assert!(
        Failed::in_directory(Failure::Damaged, directory.path())
            .copy_detail()
            .is_none()
    );
}
