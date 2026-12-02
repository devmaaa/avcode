//! Drafts the store could not save before the platform ended avcode. The
//! one termination avcode cannot refuse (the system's quit at logout or
//! restart, the Dock's Quit) waits for the store a bounded time; what is
//! still unsaved is then written once, atomically and readable only by the
//! person, to `drafts.unsaved` beside the store. The next start puts every
//! row of it that the store does not already hold into the recovery slot,
//! with its source, and removes the file once those rows are committed.

use std::collections::BTreeMap;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Instant;

use rusqlite::Connection;

use super::{Drafts, apply_changes, database, recovery};

/// The largest file read back: drafts hold at most 1 MiB each.
const MAX_BYTES: u64 = 256 * 1024 * 1024;

pub(super) fn path(store: &Path) -> PathBuf {
    store.with_extension("unsaved")
}

/// Writes `drafts` to the file before `deadline`, on its own thread so a
/// stuck disk cannot hold the shutdown longer. Logs what could not be done.
pub(super) fn write(store: &Path, drafts: &Drafts, deadline: Instant) {
    let rows: BTreeMap<&str, &str> = drafts
        .iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(key, value)| (key.as_str(), value.as_ref()))
        .collect();
    if rows.is_empty() {
        return;
    }
    let text = match serde_json::to_string(&rows) {
        Ok(text) => text,
        Err(error) => {
            log::error!("Could not encode unsaved drafts at shutdown: {error}");
            return;
        }
    };
    let file = path(store);
    let (done, written) = mpsc::channel();
    let started = thread::Builder::new()
        .name("unsaved-drafts".into())
        .spawn(move || {
            let _ = done.send(crate::data::write_atomically(&file, &text));
        });
    if let Err(error) = started {
        log::error!("Could not write unsaved drafts at shutdown: {error}");
        return;
    }
    let left = deadline.saturating_duration_since(Instant::now());
    match written.recv_timeout(left) {
        Ok(Ok(())) => log::warn!("Unsaved drafts were written beside the store at shutdown"),
        Ok(Err(error)) => log::error!("Could not write unsaved drafts at shutdown: {error}"),
        Err(_) => log::error!("Unsaved drafts were not written before shutdown ended"),
    }
}

/// Moves the file's rows into the recovery slot of the opened store, then
/// removes the file. A file that cannot be read or committed stays for the
/// next start.
pub(super) fn import(store: &Path, connection: &mut Connection, drafts: &mut Drafts) {
    let file = path(store);
    let rows = match read(&file) {
        Ok(Some(rows)) => rows,
        Ok(None) => return,
        Err(error) => {
            log::warn!("Could not read the unsaved drafts file: {error}");
            return;
        }
    };
    let changes = match recovery::keep_unsaved(drafts, &rows) {
        Ok(changes) => changes,
        Err(error) => {
            log::warn!("Could not offer the unsaved drafts: {error}");
            return;
        }
    };
    if !changes.is_empty()
        && let Err(error) = database::write(connection, &changes)
    {
        log::warn!("Could not offer the unsaved drafts: {error}");
        return;
    }
    apply_changes(drafts, &changes);
    if let Err(error) = std::fs::remove_file(&file) {
        log::warn!("Could not remove the offered unsaved drafts file: {error}");
    }
}

fn read(file: &Path) -> io::Result<Option<BTreeMap<String, String>>> {
    let mut text = String::new();
    match std::fs::File::open(file) {
        Ok(opened) => opened.take(MAX_BYTES).read_to_string(&mut text)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    serde_json::from_str(&text)
        .map(Some)
        .map_err(io::Error::other)
}
