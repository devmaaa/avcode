//! Recovery files: written at a shutdown avcode cannot refuse, never
//! replaced, read exactly once, kept when damaged, never matched to a live
//! thread; and a quit without saving that writes nothing.

use std::path::Path;
use std::{fs, io};

use avcode_events::ThreadId;

use super::super::{DraftFile, unsaved};
use super::open;

/// Writes recovery files for `rows` and waits for them.
fn write_recovery(path: &Path, rows: &[(&str, &str)]) -> Vec<std::path::PathBuf> {
    let rows = rows
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    unsaved::start_write(path, &unsaved::session(path), rows)
        .unwrap()
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap()
}

/// Every text the recovery slot offers, sorted.
fn offered(drafts: &DraftFile) -> Vec<String> {
    let mut texts = Vec::new();
    let mut after = None;
    while let Some(found) = drafts.next_recovery(after) {
        texts.push(found.text.to_owned());
        after = Some(found.key);
    }
    texts.sort();
    texts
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
    write_recovery(
        &path,
        &[("thread", "typed before the system quit"), ("empty", "")],
    );
    let drafts = open(&path)?;
    assert_eq!(
        drafts.get(&thread),
        "saved earlier",
        "the live row is untouched"
    );
    assert_eq!(offered(&drafts), ["typed before the system quit"]);
    assert!(unsaved::files(&path).is_empty(), "removed once imported");
    Ok(())
}

#[test]
fn recovery_files_are_never_replaced_and_are_read_once() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("drafts");
    drop(open(&path)?);
    let first = write_recovery(&path, &[("a", "first shutdown")]);
    let second = write_recovery(&path, &[("a", "second shutdown")]);
    assert_eq!(
        unsaved::files(&path).len(),
        2,
        "a later shutdown adds a file"
    );
    let kept = fs::read(&first[0])?;
    let drafts = open(&path)?;
    assert_eq!(offered(&drafts), ["first shutdown", "second shutdown"]);
    drop(drafts);
    // A file whose removal failed is not imported a second time.
    fs::write(&first[0], kept)?;
    let drafts = open(&path)?;
    assert_eq!(offered(&drafts).len(), 2);
    assert!(unsaved::files(&path).is_empty());
    assert!(!second[0].exists());
    Ok(())
}

#[test]
fn a_damaged_or_oversized_recovery_file_is_kept_and_named() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("drafts");
    drop(open(&path)?);
    let cut = directory.path().join("drafts.unsaved-cut");
    let bytes = b"{\"thread\":\"cut off during transfer";
    fs::write(&cut, bytes)?;
    let large = directory.path().join("drafts.unsaved-large");
    fs::write(&large, vec![b' '; unsaved::MAX_BYTES + 1])?;
    let drafts = open(&path)?;
    let damaged = drafts.damaged_recovery();
    assert_eq!(damaged.len(), 2);
    let cut_kept = directory.path().join("drafts.unsaved-cut.damaged");
    assert_eq!(fs::read(&cut_kept)?, bytes, "its bytes are untouched");
    assert!(damaged.contains(&cut_kept));
    assert!(offered(&drafts).is_empty());
    Ok(())
}

#[test]
fn a_file_from_another_store_is_offered_never_matched_to_a_thread() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("drafts");
    let thread = ThreadId::new("same-id");
    let mut drafts = open(&path)?;
    drafts.set(&thread, "this store's draft");
    drafts.flush()?;
    drop(drafts);
    write_recovery(&path, &[("same-id", "another store's text")]);
    let drafts = open(&path)?;
    assert_eq!(drafts.get(&thread), "this store's draft");
    assert_eq!(
        offered(&drafts),
        ["another store's text"],
        "offered, not merged"
    );
    Ok(())
}

#[test]
fn a_store_reopened_after_a_lock_imports_its_recovery_files() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("drafts");
    drop(open(&path)?);
    write_recovery(&path, &[("earlier", "draft from an earlier shutdown")]);
    let lock =
        rusqlite::Connection::open(path.with_extension("sqlite3")).map_err(io::Error::other)?;
    lock.execute_batch("BEGIN EXCLUSIVE")
        .map_err(io::Error::other)?;
    let mut drafts = open(&path)?;
    assert!(drafts.unreadable());
    lock.execute_batch("ROLLBACK").map_err(io::Error::other)?;
    drafts.set(&ThreadId::new("latest"), "a new draft");
    assert!(drafts.flush()?);
    assert_eq!(offered(&drafts), ["draft from an earlier shutdown"]);
    assert!(unsaved::files(&path).is_empty());
    Ok(())
}

#[test]
fn quitting_without_saving_writes_nothing_queued() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("drafts");
    let mut drafts = open(&path)?;
    let blocker =
        rusqlite::Connection::open(path.with_extension("sqlite3")).map_err(io::Error::other)?;
    blocker
        .execute_batch("BEGIN IMMEDIATE")
        .map_err(io::Error::other)?;
    drafts.set(&ThreadId::new("thread"), "never to be written");
    drafts.quit_without_saving();
    drop(blocker);
    std::thread::sleep(std::time::Duration::from_millis(600));
    let saved: i64 = rusqlite::Connection::open(path.with_extension("sqlite3"))
        .and_then(|sqlite| {
            sqlite.query_row(
                "SELECT count(*) FROM drafts WHERE key = 'thread'",
                [],
                |row| row.get(0),
            )
        })
        .map_err(io::Error::other)?;
    assert_eq!(saved, 0);
    Ok(())
}

#[test]
fn a_write_cut_short_before_its_link_is_still_found() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("drafts");
    drop(open(&path)?);
    // Whole: written and synced, the link never made.
    let whole = directory.path().join("drafts.unsaved-1-1-0.writing");
    fs::write(
        &whole,
        br#"{"thread":"complete text written before the deadline"}"#,
    )?;
    // Partial: the write itself was cut.
    let partial = directory.path().join("drafts.unsaved-2-1-0.writing");
    let bytes = br#"{"thread":"cut in the mid"#;
    fs::write(&partial, bytes)?;
    let drafts = open(&path)?;
    assert_eq!(
        offered(&drafts),
        ["complete text written before the deadline"]
    );
    assert!(!whole.exists(), "imported and removed");
    let kept = directory
        .path()
        .join("drafts.unsaved-2-1-0.writing.damaged");
    assert_eq!(fs::read(&kept)?, bytes, "the partial file is untouched");
    assert_eq!(drafts.damaged_recovery(), [kept]);
    drop(drafts);
    // Read exactly once: put back, it is not offered again.
    fs::write(
        &whole,
        br#"{"thread":"complete text written before the deadline"}"#,
    )?;
    let drafts = open(&path)?;
    assert_eq!(offered(&drafts).len(), 1);
    assert!(!whole.exists());
    Ok(())
}

#[test]
fn a_staging_copy_beside_its_linked_file_is_read_once() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("drafts");
    drop(open(&path)?);
    let text = br#"{"thread":"linked, staging removal cut"}"#;
    fs::write(directory.path().join("drafts.unsaved-3-1-0"), text)?;
    fs::write(directory.path().join("drafts.unsaved-3-1-0.writing"), text)?;
    let drafts = open(&path)?;
    assert_eq!(offered(&drafts), ["linked, staging removal cut"]);
    assert!(unsaved::files(&path).is_empty());
    Ok(())
}

#[test]
fn a_recovery_file_whose_import_failed_waits_and_a_retry_offers_it() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("drafts");
    drop(open(&path)?);
    write_recovery(&path, &[("thread", "kept at an earlier shutdown")]);
    // No room for the import's transaction, as on a full disk.
    let sqlite =
        rusqlite::Connection::open(path.with_extension("sqlite3")).map_err(io::Error::other)?;
    sqlite
        .execute_batch(
            "CREATE TRIGGER no_room BEFORE INSERT ON drafts
            BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END;",
        )
        .map_err(io::Error::other)?;
    let mut drafts = open(&path)?;
    let waiting = drafts.waiting_recovery();
    assert_eq!(waiting.len(), 1, "told as waiting");
    assert!(waiting[0].1.contains("full"), "with its reason");
    assert!(offered(&drafts).is_empty());
    // Room again: a Retry (a flush) offers it, with no restart.
    sqlite
        .execute_batch("DROP TRIGGER no_room")
        .map_err(io::Error::other)?;
    drafts.flush()?;
    assert_eq!(offered(&drafts), ["kept at an earlier shutdown"]);
    assert!(drafts.waiting_recovery().is_empty());
    Ok(())
}

#[test]
fn a_shutdown_does_not_offer_what_it_saves_live() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("drafts");
    let thread = ThreadId::new("thread");
    let mut drafts = open(&path)?;
    let blocker =
        rusqlite::Connection::open(path.with_extension("sqlite3")).map_err(io::Error::other)?;
    blocker
        .execute_batch("BEGIN EXCLUSIVE")
        .map_err(io::Error::other)?;
    drafts.set(&thread, "typed while the store failed");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !drafts.failed() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(drafts.failed(), "the store failed first");
    blocker
        .execute_batch("ROLLBACK")
        .map_err(io::Error::other)?;
    // The platform ends avcode: the writer reopens the store and saves live.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    drafts.save_at_shutdown(deadline);
    let drafts = open(&path)?;
    assert_eq!(drafts.get(&thread), "typed while the store failed");
    assert!(offered(&drafts).is_empty(), "not both live and offered");
    Ok(())
}

#[test]
fn a_draft_already_in_its_thread_is_not_offered_again() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("drafts");
    let thread = ThreadId::new("thread");
    let mut drafts = open(&path)?;
    // The store's own save landed after the shutdown wrote its file.
    drafts.set(&thread, "saved late");
    drafts.flush()?;
    drop(drafts);
    write_recovery(
        &path,
        &[
            ("thread", "saved late"),
            ("other", "typed in another thread"),
        ],
    );
    // A file from another store with the same thread and text: consumed
    // too, since the text is already in that thread's composer.
    let elsewhere = directory.path().join("elsewhere").join("drafts");
    fs::create_dir_all(directory.path().join("elsewhere"))?;
    let foreign = write_recovery(&elsewhere, &[("thread", "saved late")]);
    fs::rename(&foreign[0], directory.path().join("drafts.unsaved-9-1-0"))?;
    // The same thread with other text is still offered.
    write_recovery(&path, &[("thread", "newer text")]);
    let drafts = open(&path)?;
    assert_eq!(
        drafts.get(&thread),
        "saved late",
        "the live draft untouched"
    );
    assert_eq!(offered(&drafts), ["newer text", "typed in another thread"]);
    assert!(unsaved::files(&path).is_empty());
    Ok(())
}

#[test]
fn rows_an_earlier_avcode_wrote_are_removed_unread() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("drafts");
    drop(open(&path)?);
    // Rows an earlier build wrote (a setting, a name for the store), and a
    // file it wrote with both.
    let sqlite =
        rusqlite::Connection::open(path.with_extension("sqlite3")).map_err(io::Error::other)?;
    for (key, value) in [("\0setting:pin:codex", "/old/codex"), ("\0store", "1a-2b")] {
        sqlite
            .execute("INSERT INTO drafts VALUES (?1, ?2)", [key, value])
            .map_err(io::Error::other)?;
    }
    write_recovery(
        &path,
        &[("\0setting:folder:/work", "Codex"), ("\0store", "1a-2b")],
    );
    let mut drafts = open(&path)?;
    drafts.reconcile_threads(|_| false);
    assert!(offered(&drafts).is_empty(), "never offered as a draft");
    assert!(unsaved::files(&path).is_empty());
    let keys: Vec<String> = sqlite
        .prepare("SELECT key FROM drafts")
        .and_then(|mut keys| keys.query_map([], |row| row.get(0))?.collect())
        .map_err(io::Error::other)?;
    assert!(
        !keys
            .iter()
            .any(|key| key.starts_with("\0setting:") || key == "\0store"),
        "removed from the store: {keys:?}"
    );
    Ok(())
}
