//! Generated SQLite stores used by the long-session checks.

#[cfg(test)]
mod control_checks;
mod events;
#[cfg(feature = "snapshots")]
pub(crate) mod live;
#[cfg(test)]
mod restart_checks;
#[cfg(test)]
mod tests;

use std::fs;
use std::path::{Path, PathBuf};

use avcode_events::{DriverSpec, ThreadEvent, ThreadId, ThreadInfo, ThreadLogEntry};
pub use avcode_storage::Store;
use avcode_storage::ThreadRecord;
use rusqlite::{Connection, params};
use serde::Serialize;

pub use events::{CLOCK, NEEDLE, SEED, Session, chunk};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub const SCRIPT: &str = "generated-stress";
pub const BATCH: usize = 64;

#[derive(Debug)]
pub struct Data {
    folder: tempfile::TempDir,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Growth {
    pub entries: usize,
    pub matches: usize,
    pub database_bytes: u64,
    pub wal_bytes: u64,
    pub wal_high_bytes: u64,
    pub checkpoint_wal_bytes: u64,
    pub largest_batch_events: usize,
    pub largest_batch_json_bytes: usize,
    pub log_bytes: u64,
    pub originals: u64,
    pub original_bytes: u64,
}

impl Data {
    pub fn new() -> Result<Self> {
        Ok(Self {
            folder: tempfile::tempdir()?,
        })
    }

    pub fn path(&self) -> PathBuf {
        self.folder.path().join("threads.sqlite3")
    }

    pub fn seed(&self, sessions: &[Session], gap: bool, measure: bool) -> Result<Growth> {
        let path = self.path();
        let mut store = Store::open(&path)?;
        let mut growth = Growth::default();
        for (index, session) in sessions.iter().enumerate() {
            let id = Self::id(index);
            self.create(&mut store, &id)?;
            let mut entries = session.entries();
            loop {
                let batch: Vec<_> = entries.by_ref().take(BATCH).collect();
                if batch.is_empty() {
                    break;
                }
                growth.count(&batch, measure)?;
                append(&mut store, &id, &batch)?;
                if measure {
                    growth.wal_high_bytes = growth.wal_high_bytes.max(wal_bytes(&path)?);
                }
            }
        }
        let connection = Connection::open(&path)?;
        if gap {
            // The append path requires contiguous sequences. Damage only an
            // engine notice in the private fixture after it has committed.
            connection.execute(
                "DELETE FROM thread_log WHERE thread_id = ?1 AND seq = ?2",
                params![Self::id(0).as_str(), (events::HOLE + 1) as i64],
            )?;
        }
        if measure {
            growth.storage_sizes(&path, &connection)?;
        }
        Ok(growth)
    }

    pub fn id(index: usize) -> ThreadId {
        ThreadId::new(format!("generated-{index:04}"))
    }

    fn create(&self, store: &mut Store, thread: &ThreadId) -> Result<()> {
        store.create_thread(&ThreadRecord {
            info: ThreadInfo {
                id: thread.clone(),
                parent: None,
                driver: DriverSpec::Scripted {
                    script: SCRIPT.into(),
                },
            },
            harness_session_id: None,
            title: format!("Generated thread {thread}"),
            model: None,
            working_directory: Some(self.folder.path().to_string_lossy().into_owned()),
            permission_mode: Default::default(),
            created_at_ms: CLOCK,
            updated_at_ms: CLOCK,
            projection: Default::default(),
        })?;
        Ok(())
    }
}

impl Growth {
    fn count(&mut self, batch: &[ThreadLogEntry], measure: bool) -> Result<()> {
        self.entries += batch.len();
        self.matches += batch
            .iter()
            .map(|entry| match &entry.event {
                ThreadEvent::MessageChunk { text } | ThreadEvent::MessageCorrected { text, .. } => {
                    text.matches(NEEDLE).count()
                }
                _ => 0,
            })
            .sum::<usize>();
        if measure {
            let mut bytes = ByteCount(0);
            for entry in batch {
                serde_json::to_writer(&mut bytes, &entry.event)?;
            }
            self.largest_batch_events = self.largest_batch_events.max(batch.len());
            self.largest_batch_json_bytes = self.largest_batch_json_bytes.max(bytes.0);
        }
        Ok(())
    }

    fn storage_sizes(&mut self, path: &Path, connection: &Connection) -> Result<()> {
        self.database_bytes = fs::metadata(path)?.len();
        self.wal_bytes = wal_bytes(path)?;
        self.log_bytes = connection
            .query_row(
                "SELECT COALESCE(sum(coalesce(decoded_bytes, octet_length(event_json))), 0) FROM thread_log",
                [],
                |row| row.get::<_, i64>(0),
            )?
            .try_into()?;
        let (originals, original_bytes) = connection.query_row(
            "SELECT count(*), COALESCE(sum(coalesce(decoded_bytes, octet_length(event_json))), 0) FROM tool_payloads",
            [],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        )?;
        self.originals = originals.try_into()?;
        self.original_bytes = original_bytes.try_into()?;
        connection
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                row.get::<_, i64>(0)
            })
            .and_then(|busy| {
                if busy == 0 {
                    Ok(())
                } else {
                    Err(rusqlite::Error::ExecuteReturnedResults)
                }
            })?;
        self.checkpoint_wal_bytes = wal_bytes(path)?;
        Ok(())
    }
}

struct ByteCount(usize);

impl std::io::Write for ByteCount {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn wal_bytes(path: &Path) -> std::io::Result<u64> {
    match fs::metadata(path.with_file_name("threads.sqlite3-wal")) {
        Ok(metadata) => Ok(metadata.len()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error),
    }
}

pub(crate) fn append(store: &mut Store, id: &ThreadId, batch: &[ThreadLogEntry]) -> Result<()> {
    // This is the same append and preview transaction as the SQLite writer.
    store.append_batch_with_previews(&batch.iter().map(|entry| (id, entry)).collect::<Vec<_>>())?;
    Ok(())
}

#[cfg(feature = "snapshots")]
impl crate::Engine {
    pub fn snapshot_queue_depths(&self) -> (usize, usize) {
        (
            self.events.snapshot_peak_depth(),
            self.storage_thread
                .as_ref()
                .map_or(0, crate::StorageThread::snapshot_depth),
        )
    }
}

#[cfg(test)]
mod preparation_checks;
