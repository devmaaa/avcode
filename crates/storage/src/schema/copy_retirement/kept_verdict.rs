//! Remember comparisons that ended by keeping the copy. A cached decision never
//! authorizes removal.

use std::fs::{File, Metadata};
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::SystemTime;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::{FileIdentity, sidecar};

const CACHE_VERSION: u8 = 1;
const MAX_BYTES: u64 = 4096;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct FileStamp {
    identity: FileIdentity,
    bytes: u64,
    modified: SystemTime,
    #[cfg(unix)]
    changed: (i64, i64),
}

impl FileStamp {
    fn new(metadata: &Metadata) -> io::Result<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt as _;

        Ok(Self {
            identity: FileIdentity::of(metadata),
            bytes: metadata.len(),
            modified: metadata.modified()?,
            #[cfg(unix)]
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        })
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct DatabaseStamp {
    main: FileStamp,
    wal: Option<FileStamp>,
    journal: Option<FileStamp>,
}

impl DatabaseStamp {
    fn of(path: &Path) -> io::Result<Self> {
        Ok(Self {
            main: FileStamp::new(&path.symlink_metadata()?)?,
            wal: journal_stamp(path, "-wal")?,
            journal: journal_stamp(path, "-journal")?,
        })
    }
}

fn journal_stamp(path: &Path, suffix: &str) -> io::Result<Option<FileStamp>> {
    match sidecar(path, suffix).symlink_metadata() {
        Ok(metadata) if metadata.is_file() && metadata.len() == 0 => Ok(None),
        Ok(metadata) => FileStamp::new(&metadata).map(Some),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Stamp {
    format: u8,
    source: DatabaseStamp,
    copy: DatabaseStamp,
    // The append position and sequence of the last physical log row. File
    // stamps also capture in-place edits and deletions at the same position.
    last_entry: Option<(i64, i64)>,
}

impl Stamp {
    pub(super) fn read(source: &Path, saved: &Path, connection: &Connection) -> Option<Self> {
        use rusqlite::OptionalExtension as _;

        let source = DatabaseStamp::of(source).ok()?;
        let copy = DatabaseStamp::of(saved).ok()?;
        let last_entry = connection
            .query_row(
                "SELECT rowid, seq FROM thread_log ORDER BY rowid DESC LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .ok()?;
        Some(Self {
            format: CACHE_VERSION,
            source,
            copy,
            last_entry,
        })
    }

    pub(super) fn kept(&self, saved: &Path) -> bool {
        load(saved).as_ref() == Some(self)
    }

    pub(super) fn save_kept(&self, saved: &Path) -> io::Result<()> {
        let path = sidecar(saved, ".kept");
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        temporary.write_all(&serde_json::to_vec(self)?)?;
        temporary.persist(path)?;
        Ok(())
    }
}

fn load(saved: &Path) -> Option<Stamp> {
    let path = sidecar(saved, ".kept");
    let metadata = path.symlink_metadata().ok()?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return None;
    }
    serde_json::from_reader(File::open(path).ok()?.take(MAX_BYTES)).ok()
}

pub(super) fn clear(saved: &Path) {
    let _ = std::fs::remove_file(sidecar(saved, ".kept"));
}
