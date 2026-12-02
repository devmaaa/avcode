//! Establish descent before restart repair can append new log entries.

use std::collections::{HashMap, HashSet};
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::SystemTime;

use rusqlite::{Connection, TransactionBehavior};
use serde::{Deserialize, Serialize};

mod kept_verdict;
use super::upgrade_copy::{open_snapshot, saved_path, sidecar, sync_parent};
use super::{COMPACT_VERSION, check_integrity, version};
use crate::StorageError;
use kept_verdict::Stamp;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
struct FileIdentity {
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    created: Option<SystemTime>,
}

impl FileIdentity {
    fn of(metadata: &Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt as _;

        Self {
            #[cfg(unix)]
            device: metadata.dev(),
            #[cfg(unix)]
            inode: metadata.ino(),
            created: metadata.created().ok(),
        }
    }
}

static CURRENT_START: LazyLock<Mutex<HashMap<FileIdentity, FileIdentity>>> =
    LazyLock::new(Mutex::default);
static REPORTED: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(super) fn keep_for_current_start(source: &Path, saved: &Path) -> io::Result<()> {
    let source = FileIdentity::of(&source.metadata()?);
    let saved = FileIdentity::of(&saved.symlink_metadata()?);
    lock(&CURRENT_START).insert(saved, source);
    Ok(())
}

/// A decision made before repair, which can only be applied once the load succeeds.
#[derive(Debug)]
pub struct UpgradeCopyRetirement {
    source: PathBuf,
    saved: PathBuf,
    verified: Option<Verified>,
    stamp_to_save: Option<Stamp>,
}

#[derive(Debug)]
struct Verified {
    source: FileIdentity,
    identity: FileIdentity,
    size: u64,
    modified: SystemTime,
    data_version: i64,
}

impl Verified {
    fn new(
        source: &Path,
        metadata: &Metadata,
        connection: &Connection,
    ) -> Result<Self, StorageError> {
        Ok(Self {
            source: FileIdentity::of(&source.metadata()?),
            identity: FileIdentity::of(metadata),
            size: metadata.len(),
            modified: metadata.modified()?,
            data_version: data_version(connection)?,
        })
    }

    fn unchanged(
        &self,
        source: &Path,
        saved: &Path,
        connection: &Connection,
    ) -> Result<bool, StorageError> {
        let metadata = saved.symlink_metadata()?;
        Ok(metadata.is_file()
            && FileIdentity::of(&metadata) == self.identity
            && metadata.len() == self.size
            && metadata.modified()? == self.modified
            && FileIdentity::of(&source.metadata()?) == self.source
            && data_version(connection)? == self.data_version
            && standalone(saved)?)
    }
}

pub(crate) fn prepare(source: &Path, connection: &Connection) -> Option<UpgradeCopyRetirement> {
    let saved = saved_path(source);
    let metadata = saved.symlink_metadata().ok()?;
    let identity = FileIdentity::of(&metadata);
    let upgraded_here = lock(&CURRENT_START).get(&identity).copied();
    if upgraded_here.is_some_and(|upgraded| {
        source
            .metadata()
            .is_ok_and(|current| FileIdentity::of(&current) == upgraded)
    }) {
        return None;
    }
    let stamp = Stamp::read(source, &saved, connection);
    let cached = stamp.as_ref().is_some_and(|stamp| stamp.kept(&saved));
    let verified = if cached {
        None
    } else {
        verify(source, &saved, &metadata, connection).ok().flatten()
    };
    if upgraded_here.is_some() && verified.is_some() {
        return None;
    }
    let stamp_to_save = if !cached && verified.is_none() {
        stamp
    } else {
        None
    };
    Some(UpgradeCopyRetirement {
        source: source.to_owned(),
        saved,
        verified,
        stamp_to_save,
    })
}

impl UpgradeCopyRetirement {
    pub(crate) fn finish(self, connection: &mut Connection) -> Option<PathBuf> {
        let Self {
            source,
            saved,
            verified,
            stamp_to_save,
        } = self;
        if let Some(verified) = verified
            && matches!(retire(&source, &saved, &verified, connection), Ok(true))
        {
            kept_verdict::clear(&saved);
            return None;
        }
        if saved.symlink_metadata().is_err() {
            return None;
        }
        if let Some(stamp) = stamp_to_save
            && Stamp::read(&source, &saved, connection).as_ref() == Some(&stamp)
            && let Err(error) = stamp.save_kept(&saved)
        {
            log::debug!("could not remember the retained thread store copy: {error}");
        }
        if lock(&REPORTED).insert(saved.clone()) {
            log::warn!("{}", notice(&saved));
        }
        Some(saved)
    }
}

pub(crate) fn notice(path: &Path) -> String {
    format!(
        "avcode kept the older copy at {} because it could not verify that your current threads include everything in it. You can delete the copy when you no longer need it.",
        path.display()
    )
}

fn retire(
    source: &Path,
    saved: &Path,
    verified: &Verified,
    connection: &mut Connection,
) -> Result<bool, StorageError> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !verified.unchanged(source, saved, &transaction)? {
        return Ok(false);
    }
    fs::remove_file(saved)?;
    if let Err(error) = sync_parent(saved) {
        log::warn!("could not sync the folder after retiring the thread store copy: {error}");
    }
    Ok(true)
}

fn verify(
    source: &Path,
    saved: &Path,
    metadata: &Metadata,
    connection: &Connection,
) -> Result<Option<Verified>, StorageError> {
    if !metadata.is_file() || !standalone(saved)? {
        return Ok(None);
    }
    let verified = Verified::new(source, metadata, connection)?;
    let copy = open_snapshot(saved)?;
    let old = version(&copy)?;
    if !(1..COMPACT_VERSION).contains(&old) {
        return Ok(None);
    }
    check_integrity(&copy)?;
    if !covers_copy(connection, &copy, old)? || !verified.unchanged(source, saved, connection)? {
        return Ok(None);
    }
    Ok(Some(verified))
}

fn standalone(saved: &Path) -> io::Result<bool> {
    for suffix in ["-wal", "-journal"] {
        match sidecar(saved, suffix).symlink_metadata() {
            Ok(metadata) if metadata.len() == 0 && metadata.is_file() => {}
            Ok(_) => return Ok(false),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(true)
}

fn covers_copy(current: &Connection, copy: &Connection, old: i32) -> rusqlite::Result<bool> {
    let mut saved = copy.prepare(
        "SELECT id, (SELECT max(seq) FROM thread_log WHERE thread_id = threads.id)
         FROM threads",
    )?;
    let mut known = current.prepare(
        "SELECT threads.id IS NOT NULL,
                CASE WHEN threads.id IS NOT NULL
                     THEN (SELECT max(seq) FROM thread_log WHERE thread_id = ?1)
                     ELSE deleted_through_seq END
         FROM used_thread_ids LEFT JOIN threads USING (id) WHERE used_thread_ids.id = ?1",
    )?;
    let mut matched = false;
    let mut rows = saved.query([])?;
    while let Some(row) = rows.next()? {
        matched = true;
        let id: String = row.get(0)?;
        let last: Option<i64> = row.get(1)?;
        let mut matches = known.query([&id])?;
        let Some(found) = matches.next()? else {
            return Ok(false);
        };
        let present: bool = found.get(0)?;
        let current_last: Option<i64> = found.get(1)?;
        if last > current_last {
            return Ok(false);
        }
        if present
            && let Some(last) = last
            && !super::copy_contents::same_log_prefix(current, copy, &id, last, old >= 11)?
        {
            return Ok(false);
        }
    }
    if old >= 7 {
        let mut saved_ids = copy.prepare("SELECT id FROM used_thread_ids")?;
        let mut rows = saved_ids.query([])?;
        while let Some(row) = rows.next()? {
            matched = true;
            if !known.exists([row.get::<_, String>(0)?])? {
                return Ok(false);
            }
        }
    }
    if !matched {
        // An empty install has nothing to recover. A file with orphaned rows
        // still has saved data even if there is no thread record for it.
        return Ok(!copy
            .prepare("SELECT 1 FROM thread_log LIMIT 1")?
            .exists([])?
            && (old < 11
                || !copy
                    .prepare("SELECT 1 FROM tool_payloads LIMIT 1")?
                    .exists([])?));
    }
    Ok(true)
}

fn data_version(connection: &Connection) -> rusqlite::Result<i64> {
    connection.pragma_query_value(None, "data_version", |row| row.get(0))
}

#[cfg(test)]
mod tests;
