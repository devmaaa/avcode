use std::io::Write as _;
use std::{fs, io};

use avcode_engine::{Engine, EngineConfig};
use avcode_events::{DriverSpec, ModelChoice, PermissionMode};

use super::{
    first::{Place, Settings, Start},
    *,
};

#[test]
fn draft_limit_counts_replaced_and_inserted_utf8_bytes() {
    for (current, removed, added, accepted) in [
        (0, 0, MAX_DRAFT_BYTES, true),
        (0, 0, MAX_DRAFT_BYTES + 1, false),
        (MAX_DRAFT_BYTES, 0, "🙂".len(), false),
        (MAX_DRAFT_BYTES, 4, "🙂".len(), true),
        (MAX_DRAFT_BYTES, 4, 5, false),
        (MAX_DRAFT_BYTES, 2, 0, true),
    ] {
        assert_eq!(accepts_edit(current, removed, added), accepted);
    }
}

#[test]
fn imports_previous_drafts_once_and_keeps_the_unplaced_first_message() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("drafts");
    let mut old = fs::File::create(&path)?;
    old.write_all(b"avcode drafts 1\n61\t6f6e65\n62\t\xff\n006e657720746872656164\t6669727374\n")?;
    let original = fs::read(&path)?;
    let mut file = open(&path)?;
    let thread = ThreadId::new("a");
    assert_eq!(file.get(&thread), "one");
    assert_eq!(file.next_recovery(None).unwrap().text, "first");
    file.set(&thread, "");
    file.flush()?;
    drop(file);
    let file = open(&path)?;
    assert_eq!(file.get(&thread), "");
    assert_eq!(file.next_recovery(None).unwrap().text, "first");
    assert_eq!(fs::read(path)?, original);
    Ok(())
}

#[test]
fn drafts_survive_reopening_at_their_own_folder_and_parent() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("drafts");
    let mut file = open(&path)?;
    let root = Place::new(Some("/root"), None);
    let child = Place::new(Some("/root"), Some(&ThreadId::new("parent")));
    let other = Place::new(Some("/other"), None);
    let settings = Settings {
        driver: Some(DriverSpec::Codex),
        choice: ModelChoice {
            model: Some("picked".into()),
            reasoning_level: None,
        },
        mode: PermissionMode::ReadOnly,
    };
    file.set_first(&root, "root", settings.clone());
    file.set_first(&child, "child", settings.clone());
    file.flush()?;
    drop(file);
    let mut file = open(&path)?;
    assert_eq!(file.first(&root).unwrap().text, "root");
    assert_eq!(file.first(&child).unwrap().text, "child");
    assert_eq!(file.first(&root).unwrap().settings, settings);
    assert!(file.first(&other).is_none());
    assert!(!file.move_first(&root, &child));
    assert!(file.move_first(&root, &other));
    let started = ThreadId::new("started");
    file.record_start(&other, &started)?;
    file.finish_start(&other, &started);
    file.flush()?;
    drop(file);
    let file = open(&path)?;
    assert!(file.first(&root).is_none() && file.first(&other).is_none());
    assert_eq!(file.first(&child).unwrap().text, "child");
    assert_eq!(file.get(&started), "");
    Ok(())
}

#[test]
fn an_unknown_file_is_kept_and_pending_edits_fail_flush() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("drafts");
    fs::write(&path, "avcode drafts 8\n")?;
    let mut file = open(&path)?;
    file.set(&ThreadId::new("thread"), "unsaved");
    assert!(file.flush().is_err());
    assert_eq!(fs::read_to_string(path)?, "avcode drafts 8\n");
    Ok(())
}

#[test]
fn retry_reopens_after_a_startup_failure_and_preserves_other_rows() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("drafts");
    let blocked = path.with_extension("sqlite3");
    fs::create_dir(&blocked)?;
    fs::write(&path, "avcode drafts 1\n61\t6f6e65\n")?;
    let mut drafts = open(&path)?;
    let edit = ThreadId::new("edit");
    drafts.set(&edit, "keep me");
    assert!(drafts.flush().is_err());
    fs::remove_dir(blocked)?;
    drafts.flush()?;
    assert_eq!(drafts.get(&ThreadId::new("a")), "one");
    assert_eq!(drafts.get(&edit), "keep me");
    Ok(())
}

#[test]
fn a_busy_database_reports_failure_before_the_next_save_interval() -> io::Result<()> {
    use std::sync::mpsc;
    use std::time::Duration;

    let directory = tempfile::tempdir()?;
    let path = directory.path().join("drafts");
    let mut drafts = open(&path)?;
    let blocker =
        rusqlite::Connection::open(path.with_extension("sqlite3")).map_err(io::Error::other)?;
    blocker
        .execute_batch("BEGIN IMMEDIATE")
        .map_err(io::Error::other)?;
    drafts.set(&ThreadId::new("t"), "kept");
    let (reply, result) = mpsc::channel();
    let worker = std::thread::spawn(move || reply.send(drafts.flush()).unwrap());
    let failure = result.recv_timeout(Duration::from_millis(300));
    drop(blocker);
    worker.join().unwrap();
    assert!(
        failure
            .expect("SQLite busy wait exceeded one save interval")
            .is_err()
    );
    Ok(())
}

fn open(path: &Path) -> io::Result<DraftFile> {
    let db = path.with_file_name("threads.sqlite3");
    let (mut engine, _) = avcode_engine::start(EngineConfig::default().database_path(db))?;
    DraftFile::open(path, engine.take_data_folder_lease().unwrap())
}

#[test]
fn the_draft_writer_keeps_the_same_lease_after_the_engine_closes() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("drafts");
    let holder = open(&path)?;
    let error = open(&path).err().unwrap();
    let kind = error
        .get_ref()
        .and_then(|error| error.downcast_ref::<avcode_engine::DatabaseOpenError>())
        .map(|error| error.kind);
    assert_eq!(
        kind,
        Some(avcode_engine::DatabaseOpenFailure::AlreadyRunning)
    );
    drop(holder);
    assert!(open(&path).is_ok());
    Ok(())
}

#[test]
fn a_version_one_database_keeps_its_rows_and_can_record_a_start() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("drafts");
    let place = Place::new(Some("/prepared"), None);
    let sqlite = rusqlite::Connection::open(path.with_extension("sqlite3")).unwrap();
    sqlite
        .execute_batch(
            "CREATE TABLE drafts (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
        PRAGMA user_version = 1;",
        )
        .unwrap();
    let settings = settings();
    let legacy = format!("{}\nfirst", serde_json::to_string(&settings).unwrap());
    sqlite
        .execute(
            "INSERT INTO drafts VALUES (?1, ?2)",
            (place.0.as_str(), legacy),
        )
        .unwrap();
    drop(sqlite);
    let mut file = open(&path)?;
    let first = file.first(&place).unwrap();
    assert_eq!(first.settings, settings);
    assert_eq!(first.start, Start::Ready);
    assert_eq!(first.text, "first");
    let id = Engine::new_thread_id();
    file.record_start(&place, &id)?;
    drop(file);
    let file = open(&path)?;
    assert_eq!(file.first(&place).unwrap().start, Start::Starting(id));
    Ok(())
}

fn settings() -> Settings {
    Settings {
        driver: Some(DriverSpec::Scripted {
            script: "markdown-tour".into(),
        }),
        choice: ModelChoice::default(),
        mode: PermissionMode::Ask,
    }
}

mod crash;

#[test]
fn retry_keeps_an_unseen_draft_beside_the_new_edit() -> io::Result<()> {
    check_unseen_draft("typed while unavailable")
}

#[test]
fn retry_keeps_an_unseen_draft_after_send_cleared_the_composer() -> io::Result<()> {
    check_unseen_draft("")
}

fn check_unseen_draft(latest: &str) -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("drafts");
    let thread = ThreadId::new("thread");
    let mut initial = open(&path)?;
    initial.set(&thread, "draft written yesterday");
    initial.flush()?;
    drop(initial);
    let (connection, _) = database::open(&path)?;
    connection
        .pragma_update(None, "user_version", 2)
        .map_err(io::Error::other)?;
    drop(connection);

    let disk = path.with_extension("sqlite3");
    let saved = path.with_extension("saved");
    fs::rename(&disk, &saved)?;
    fs::create_dir(&disk)?;
    let mut drafts = open(&path)?;
    assert!(drafts.unreadable());
    assert!(drafts.get(&thread).is_empty());
    drafts.set(&thread, "typed while unavailable");
    if latest.is_empty() {
        drafts.set(&thread, "");
    }
    fs::remove_dir(&disk)?;
    fs::rename(saved, disk)?;

    assert!(drafts.flush()?);
    assert_eq!(drafts.get(&thread), latest);
    drop(drafts);
    let mut drafts = open(&path)?;
    let earlier = drafts.next_recovery(None).unwrap();
    assert_eq!(earlier.text, "draft written yesterday");
    assert!(matches!(earlier.source, recovery::Source::Thread("thread")));
    let key = earlier.key.to_owned();
    let place = Place::new(Some("/prepared"), None);
    drafts.set_first(&place, "keep this first draft", settings());
    assert!(!drafts.recover_first(&key, &place, settings()));
    assert!(drafts.recovery(&key).is_some());
    drafts.set_first(&place, "", settings());
    assert!(drafts.recover_first(&key, &place, settings()));
    drafts.flush()?;
    assert!(drafts.recovery(&key).is_none());
    assert_eq!(
        drafts.first(&place).unwrap().text,
        "draft written yesterday"
    );
    assert_eq!(drafts.get(&thread), latest);
    Ok(())
}

#[test]
fn an_unseen_first_message_waits_for_its_start_to_be_reconciled() -> io::Result<()> {
    for exists in [true, false] {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("drafts");
        let place = Place::new(Some("/prepared"), Some(&ThreadId::new("parent")));
        let started = Engine::new_thread_id();
        let mut initial = open(&path)?;
        initial.set_first(&place, "earlier first message", settings());
        initial.record_start(&place, &started)?;
        drop(initial);
        let disk = path.with_extension("sqlite3");
        let saved = path.with_extension("saved");
        fs::rename(&disk, &saved)?;
        fs::create_dir(&disk)?;
        let mut drafts = open(&path)?;
        drafts.set_first(&place, "current first message", settings());
        assert_eq!(drafts.first(&place).unwrap().text, "current first message");
        fs::remove_dir(&disk)?;
        fs::rename(saved, disk)?;

        assert!(drafts.flush()?);
        assert!(drafts.next_recovery(None).is_none());
        drafts.reconcile_starts(|id| exists && id == &started);
        if exists {
            assert!(drafts.next_recovery(None).is_none());
        } else {
            let earlier = drafts.next_recovery(None).unwrap();
            assert_eq!(earlier.text, "earlier first message");
            assert!(matches!(
                earlier.source,
                recovery::Source::NewThread {
                    folder: "/prepared",
                    parent: "parent"
                }
            ));
        }
        assert_eq!(drafts.first(&place).unwrap().text, "current first message");
    }
    Ok(())
}

#[test]
fn a_failed_save_leaves_the_edit_available_to_the_next_action() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("drafts");
    let disk = path.with_extension("sqlite3");
    fs::create_dir(&disk)?;
    let mut drafts = open(&path)?;
    let thread = ThreadId::new("thread");
    assert!(!drafts.dirty());
    drafts.set(&thread, "a");

    for _ in 0..3 {
        next_action(&mut drafts);
        assert!(drafts.failed() && drafts.dirty());
        assert_eq!(drafts.get(&thread), "a");
    }
    drafts.set(&thread, "");
    next_action(&mut drafts);
    assert!(drafts.failed() && drafts.dirty());
    fs::remove_dir(disk)?;
    drafts.flush()?;
    assert!(!drafts.failed() && !drafts.dirty());
    Ok(())
}

/// What an action's background flush does, on the test's thread.
fn next_action(drafts: &mut DraftFile) {
    if drafts.dirty() {
        drafts.flushing = Some(Changes::new());
        let result = drafts.writer.as_ref().unwrap().flush();
        let _ = drafts.end_flush(result);
    }
}

#[test]
fn edits_made_while_a_background_flush_is_out_stay_over_the_reopened_rows() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("drafts");
    let thread = ThreadId::new("thread");
    let other = ThreadId::new("other");
    let mut initial = open(&path)?;
    initial.set(&other, "saved before");
    initial.flush()?;
    drop(initial);
    let disk = path.with_extension("sqlite3");
    let saved = path.with_extension("saved");
    fs::rename(&disk, &saved)?;
    fs::create_dir(&disk)?;
    let mut drafts = open(&path)?;
    assert!(drafts.unreadable());
    drafts.set(&thread, "typed before the flush");
    fs::remove_dir(&disk)?;
    fs::rename(saved, &disk)?;
    // The flush leaves; the writer reopens the store and answers; the
    // person types on before the answer reaches the window.
    drafts.flushing = Some(Changes::new());
    let result = drafts.writer.as_ref().unwrap().flush();
    drafts.set(&thread, "typed while it was out");
    assert!(drafts.end_flush(result)?);
    assert!(!drafts.unreadable());
    assert_eq!(drafts.get(&other), "saved before");
    assert_eq!(drafts.get(&thread), "typed while it was out");
    drafts.flush()?;
    drop(drafts);
    let drafts = open(&path)?;
    assert_eq!(drafts.get(&thread), "typed while it was out");
    Ok(())
}

#[test]
fn a_start_is_sent_only_after_its_save_and_a_failed_save_frees_the_message() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("drafts");
    let mut drafts = open(&path)?;
    let place = Place::new(Some("/prepared"), None);
    drafts.set_first(&place, "first", settings());
    let failed = Engine::new_thread_id();
    drafts.mark_start(&place, failed.clone())?;
    assert!(
        drafts.first_locked(&place),
        "marked, the message can't be sent twice"
    );
    assert!(!drafts.start_saved(&place, &failed, false));
    assert!(!drafts.first_locked(&place), "a failed save frees it again");
    let started = Engine::new_thread_id();
    drafts.mark_start(&place, started.clone())?;
    drafts.flush()?;
    assert!(drafts.start_saved(&place, &started, true));
    assert!(
        !drafts.start_saved(&place, &failed, true),
        "an older start is no longer marked"
    );
    Ok(())
}

#[test]
fn a_marked_start_survives_a_thread_list_while_its_save_is_out() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let mut drafts = open(&directory.path().join("drafts"))?;
    let place = Place::new(Some("/prepared"), None);
    drafts.set_first(&place, "first", settings());
    let id = Engine::new_thread_id();
    drafts.mark_start(&place, id.clone())?;
    drafts.reconcile_starts(|_| false);
    assert!(
        drafts.first_locked(&place),
        "a listing settled a start not yet sent"
    );
    assert!(drafts.start_saved(&place, &id, true));
    Ok(())
}

#[test]
fn a_draft_kept_for_recovery_leaves_its_thread_and_names_it() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("drafts");
    let mut drafts = open(&path)?;
    let thread = ThreadId::new("deleted");
    drafts.set(&thread, "restored while deleting");
    drafts.keep_for_recovery(&thread);
    drafts.flush()?;
    drop(drafts);
    let drafts = open(&path)?;
    assert!(drafts.get(&thread).is_empty());
    let kept = drafts.next_recovery(None).unwrap();
    assert_eq!(kept.text, "restored while deleting");
    assert!(matches!(kept.source, recovery::Source::Thread("deleted")));
    Ok(())
}

#[test]
fn drafts_left_unsaved_at_shutdown_are_offered_at_the_next_start() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("drafts");
    let thread = ThreadId::new("thread");
    let mut drafts = open(&path)?;
    drafts.set(&thread, "saved earlier");
    drafts.flush()?;
    drop(drafts);
    // The store never saw the newer text: shutdown wrote it beside it.
    let unsaved = Drafts::from([
        (thread.0.clone(), "typed before the system quit".into()),
        ("unchanged".into(), "".into()),
    ]);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    unsaved::write(&path, &unsaved, deadline);
    assert!(unsaved::path(&path).exists());
    let drafts = open(&path)?;
    assert_eq!(
        drafts.get(&thread),
        "saved earlier",
        "the store's row is kept"
    );
    let offered = drafts.next_recovery(None).unwrap();
    assert_eq!(offered.text, "typed before the system quit");
    assert!(matches!(offered.source, recovery::Source::Thread("thread")));
    assert!(!unsaved::path(&path).exists(), "removed once offered");
    Ok(())
}

#[test]
fn a_draft_whose_thread_is_gone_or_unknown_is_offered_not_erased() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let mut drafts = open(&directory.path().join("drafts"))?;
    drafts.set(&ThreadId::new("listed"), "kept in place");
    drafts.set(&ThreadId::new("gone"), "deleted while avcode was closed");
    drafts.write([("\0future-kind".into(), "a row from a newer avcode".into())]);
    drafts.reconcile_threads(|id| id.as_str() == "listed");
    assert_eq!(drafts.get(&ThreadId::new("listed")), "kept in place");
    assert!(drafts.get(&ThreadId::new("gone")).is_empty());
    let mut offered = Vec::new();
    let mut after = None;
    while let Some(found) = drafts.next_recovery(after) {
        offered.push(found.text.to_owned());
        after = Some(found.key);
    }
    offered.sort();
    assert_eq!(
        offered,
        [
            "a row from a newer avcode",
            "deleted while avcode was closed"
        ]
    );
    Ok(())
}

#[test]
fn recovery_keeps_multiple_earlier_drafts_and_the_imported_message() -> io::Result<()> {
    let mut rows = Drafts::from([
        (legacy::FIRST_MESSAGE.into(), "imported".into()),
        ("a".into(), "earlier a".into()),
        ("b".into(), "earlier b".into()),
    ]);
    let writes = recovery::protect_unseen(
        &rows,
        &Drafts::from([("a".into(), "new a".into()), ("b".into(), "".into())]),
    )?;
    apply_changes(&mut rows, &writes);
    let writes = recovery::protect_unseen(&rows, &Drafts::from([("a".into(), "latest a".into())]))?;
    apply_changes(&mut rows, &writes);

    let drafts = DraftFile {
        drafts: rows,
        ..DraftFile::default()
    };
    let imported = drafts.next_recovery(None).unwrap();
    let a = drafts.next_recovery(Some(imported.key)).unwrap();
    let b = drafts.next_recovery(Some(a.key)).unwrap();
    let newer_a = drafts.next_recovery(Some(b.key)).unwrap();
    assert_eq!(
        [imported.text, a.text, b.text, newer_a.text],
        ["imported", "earlier a", "earlier b", "new a"],
    );
    assert!(drafts.next_recovery(Some(newer_a.key)).is_none());
    assert_eq!(drafts.get(&ThreadId::new("a")), "latest a");
    assert!(drafts.get(&ThreadId::new("b")).is_empty());
    Ok(())
}
