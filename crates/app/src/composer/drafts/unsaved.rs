//! Drafts the store may not save before the platform ends avcode. At the
//! termination avcode cannot refuse (the Dock's Quit, logout or restart),
//! the unsaved drafts are written at once to recovery files beside the
//! store, before and alongside the store's own save, so a stalled store
//! cannot use up their time; if the store's save then succeeds within the
//! bound, the files are removed.
//!
//! Each shutdown writes new, uniquely named files and never replaces one
//! that exists. Every successful open of the store (startup, Retry, reopen
//! after a lock) imports every recovery file present, each in one
//! transaction that also records the file's name, so a file whose removal
//! failed is never imported twice. Rows become recovery rows naming their
//! source and are never written over a live thread, so a file from another
//! store is still offered as the person's text. The one exception: a row
//! whose thread already holds the same text, as when the store's own save
//! landed after the shutdown's deadline, is consumed without an offer,
//! whichever store wrote the file: the text is already in that thread's
//! composer. A file that cannot be read
//! or is over the size limit is kept untouched under a name ending in
//! `.damaged`, and the window says where it is. A file whose write was cut
//! short before it was put in place (still named `….writing`) is read the
//! same way: imported once when whole, kept and named when partial.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read as _, Write as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;

use rusqlite::Connection;

use super::{Drafts, apply_changes, database, recovery, writer::Changes};

/// The largest recovery file written or read back. A draft holds at most
/// 1 MiB, so drafts beyond it go to further files.
pub(super) const MAX_BYTES: usize = 64 * 1024 * 1024;
const DAMAGED: &str = ".damaged";
/// The name a recovery file is written under until it is synced.
const STAGING: &str = ".writing";
/// The draft row recording that a recovery file was imported.
pub(super) const IMPORTED: &str = "\0imported:";

/// Starts writing `rows` to new recovery files beside `store` on their own
/// thread. The answer lists the files written, once each is synced and in
/// place.
pub(super) fn start_write(
    store: &Path,
    session: &str,
    rows: BTreeMap<String, String>,
) -> Option<mpsc::Receiver<Vec<PathBuf>>> {
    let (done, written) = mpsc::channel();
    let store = store.to_owned();
    let session = session.to_owned();
    let started = thread::Builder::new()
        .name("unsaved-drafts".into())
        .spawn(move || {
            let mut files = Vec::new();
            for (index, chunk) in chunks(rows).into_iter().enumerate() {
                match write_new(&store, &session, index, &chunk) {
                    Ok(file) => files.push(file),
                    Err(error) => log::error!("Could not write unsaved drafts: {error}"),
                }
            }
            let _ = done.send(files);
        });
    match started {
        Ok(_) => Some(written),
        Err(error) => {
            log::error!("Could not write unsaved drafts: {error}");
            None
        }
    }
}

/// The rows as encoded files, each within [`MAX_BYTES`].
fn chunks(rows: BTreeMap<String, String>) -> Vec<String> {
    let mut files = Vec::new();
    let mut current = BTreeMap::new();
    let mut size = 2;
    for (key, value) in rows {
        let row = key.len() + value.len() + 16;
        if size + row > MAX_BYTES && !current.is_empty() {
            files.extend(encode(&std::mem::take(&mut current)));
            size = 2;
        }
        size += row;
        current.insert(key, value);
    }
    if !current.is_empty() {
        files.extend(encode(&current));
    }
    files
}

fn encode(rows: &BTreeMap<String, String>) -> Option<String> {
    serde_json::to_string(rows)
        .inspect_err(|error| log::error!("Could not encode unsaved drafts: {error}"))
        .ok()
        .filter(|text| text.len() <= MAX_BYTES)
}

/// A new file, synced, put in place without replacing anything.
/// A name no earlier file has: every file one shutdown writes starts with
/// it, so that shutdown's own writer can leave them for the next start.
pub(super) fn session(store: &Path) -> String {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    format!("{}-{nonce}-{}", prefix(store), std::process::id())
}

fn write_new(store: &Path, session: &str, index: usize, text: &str) -> io::Result<PathBuf> {
    let name = format!("{session}-{index}");
    let file = store.with_file_name(&name);
    let staging = store.with_file_name(format!("{name}{STAGING}"));
    let mut opened = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&staging)?;
    let result = (|| {
        opened.write_all(text.as_bytes())?;
        opened.sync_all()?;
        // A link fails if the name exists: an earlier file is never replaced.
        fs::hard_link(&staging, &file)
    })();
    let _ = fs::remove_file(&staging);
    result.map(|()| file)
}

/// The name every recovery file of `store` starts with.
fn prefix(store: &Path) -> String {
    let stem = store.file_name().map_or_else(
        || "drafts".into(),
        |name| name.to_string_lossy().into_owned(),
    );
    format!("{stem}.unsaved")
}

/// The recovery files beside `store` waiting to be imported, and the ones
/// kept as damaged.
fn listed(store: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let prefix = prefix(store);
    let folder = store.parent().unwrap_or_else(|| Path::new("."));
    let mut waiting = Vec::new();
    let mut damaged = Vec::new();
    let Ok(entries) = fs::read_dir(folder) else {
        return (waiting, damaged);
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(&prefix) {
            continue;
        }
        // A write cut short before its link: read like any recovery file,
        // unless the link was made and only its removal was cut short.
        if let Some(linked) = name.strip_suffix(STAGING)
            && folder.join(linked).exists()
        {
            let _ = fs::remove_file(entry.path());
            continue;
        }
        if name.ends_with(DAMAGED) {
            damaged.push(entry.path());
        } else {
            waiting.push(entry.path());
        }
    }
    waiting.sort();
    (waiting, damaged)
}

/// What an import found.
#[derive(Default)]
pub(super) struct Imported {
    /// Some rows were added to the recovery slot.
    pub(super) any: bool,
    /// Files kept untouched because they could not be read back.
    pub(super) damaged: Vec<PathBuf>,
    /// Files whose import failed (no room, a busy store): still waiting,
    /// with the reason, for a Retry.
    pub(super) waiting: Vec<(PathBuf, String)>,
}

/// Imports every recovery file beside the opened store into its recovery
/// slot, one transaction per file, and removes each once committed. Files
/// of a shutdown named in `own` are left for the next start: that
/// shutdown's writer must not offer what it is itself saving live.
pub(super) fn import(
    store: &Path,
    connection: &mut Connection,
    drafts: &mut Drafts,
    own: &[String],
) -> Imported {
    let (waiting, mut damaged) = listed(store);
    let mut imported = Imported::default();
    for file in waiting {
        let name = file
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        if own.iter().any(|session| name.starts_with(session.as_str())) {
            continue;
        }
        // One id for a file and its unlinked staging copy: read once.
        let id = file.file_name().map_or_else(String::new, |name| {
            let name = name.to_string_lossy();
            name.strip_suffix(STAGING).unwrap_or(&name).to_owned()
        });
        let record = format!("{IMPORTED}{id}");
        if drafts.contains_key(&record) {
            // Imported before; only its removal failed.
            let _ = fs::remove_file(&file);
            continue;
        }
        let mut rows = match read(&file) {
            Ok(rows) => rows,
            Err(error) => {
                log::warn!("A recovery file could not be read and is kept: {error}");
                let kept = PathBuf::from(format!("{}{DAMAGED}", file.display()));
                match fs::rename(&file, &kept) {
                    Ok(()) => damaged.push(kept),
                    Err(_) => damaged.push(file),
                }
                continue;
            }
        };
        consume_saved(drafts, &mut rows);
        let mut changes = match recovery::keep_unsaved(drafts, &rows) {
            Ok(changes) => changes,
            Err(error) => {
                log::warn!("Could not offer a recovery file: {error}");
                continue;
            }
        };
        changes.insert(record, "1".into());
        if let Err(error) = database::write(connection, &changes) {
            log::warn!("Could not import a recovery file; it is kept: {error}");
            imported.waiting.push((file, error.to_string()));
            continue;
        }
        imported.any |= changes.len() > 1;
        apply_changes(drafts, &changes);
        if let Err(error) = fs::remove_file(&file) {
            log::warn!("Could not remove an imported recovery file: {error}");
        }
    }
    imported.damaged = damaged;
    imported
}

/// Leaves only the rows to offer: a row whose thread already holds the
/// same text is consumed, and rows an earlier avcode wrote that are not
/// drafts are dropped.
fn consume_saved(drafts: &Drafts, rows: &mut BTreeMap<String, String>) {
    rows.retain(|key, text| {
        let shown = drafts.get(key).is_some_and(|live| live.as_ref() == text);
        !database::old_row(key) && !shown
    });
}

fn read(file: &Path) -> io::Result<BTreeMap<String, String>> {
    let mut text = String::new();
    fs::File::open(file)?
        .take(MAX_BYTES as u64 + 1)
        .read_to_string(&mut text)?;
    if text.len() > MAX_BYTES {
        return Err(io::Error::other("the recovery file is over the size limit"));
    }
    serde_json::from_str(&text).map_err(io::Error::other)
}

/// Removes recovery files the store's own save made unnecessary.
pub(super) fn remove(files: &[PathBuf]) {
    for file in files {
        if let Err(error) = fs::remove_file(file) {
            log::warn!("Could not remove a recovery file the store no longer needs: {error}");
        }
    }
}

#[cfg(test)]
pub(super) fn files(store: &Path) -> Vec<PathBuf> {
    listed(store).0
}

/// Rows to write: every changed draft not yet saved, as text.
pub(super) fn rows(changes: &Changes) -> BTreeMap<String, String> {
    changes
        .iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(key, value)| (key.clone(), value.to_string()))
        .collect()
}
