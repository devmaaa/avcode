use std::io::Write as _;
use std::{fs, io};

use avcode_events::{DriverSpec, ModelChoice, PermissionMode};

use super::{
    first::{Place, Settings},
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
    let mut file = DraftFile::open(&path);
    let thread = ThreadId::new("a");
    assert_eq!(file.get(&thread), "one");
    assert_eq!(file.unplaced_first(), "first");
    file.set(&thread, "");
    file.flush()?;
    let file = DraftFile::open(&path);
    assert_eq!(file.get(&thread), "");
    assert_eq!(file.unplaced_first(), "first");
    assert_eq!(fs::read(path)?, original);
    Ok(())
}

#[test]
fn drafts_survive_reopening_at_their_own_folder_and_parent() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("drafts");
    let mut file = DraftFile::open(&path);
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
    file.set_first(&root, "root", &settings);
    file.set_first(&child, "child", &settings);
    file.flush()?;
    let mut file = DraftFile::open(&path);
    assert_eq!(file.first(&root).unwrap().text, "root");
    assert_eq!(file.first(&child).unwrap().text, "child");
    assert_eq!(file.first(&root).unwrap().settings, settings);
    assert!(file.first(&other).is_none());
    assert!(!file.move_first(&root, &child));
    assert!(file.move_first(&root, &other));
    let started = ThreadId::new("started");
    file.start_first(&other, &started, "root".into());
    file.flush()?;
    let file = DraftFile::open(&path);
    assert!(file.first(&root).is_none() && file.first(&other).is_none());
    assert_eq!(file.first(&child).unwrap().text, "child");
    assert_eq!(file.get(&started), "root");
    Ok(())
}

#[test]
fn an_unknown_file_is_kept_and_pending_edits_fail_flush() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("drafts");
    fs::write(&path, "avcode drafts 8\n")?;
    let mut file = DraftFile::open(&path);
    file.set(&ThreadId::new("thread"), "unsaved");
    assert!(file.flush().is_err());
    assert_eq!(fs::read_to_string(path)?, "avcode drafts 8\n");
    Ok(())
}
