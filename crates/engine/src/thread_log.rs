//! Thread logs and where they are kept.
//!
//! The synchronous in-memory log interface. The engine's storage receiver
//! uses it when no SQLite file was configured.

pub(crate) mod recording;
pub(crate) mod retained_output;

use std::fmt;

use avcode_events::{
    RejectionKind, ReplayPage, Seq, ThreadEvent, ThreadId, ThreadLogEntry, ThreadLogPage,
};

/// Opens thread logs. Shared by the whole engine.
pub trait LogStore: Send + Sync + fmt::Debug {
    /// Opens the log of a thread, creating an empty one if the thread has none.
    fn open(&self, thread: &ThreadId) -> Result<Box<dyn ThreadLog>, LogError>;
}

/// The log of one thread. Owned by that thread's task alone.
pub trait ThreadLog: Send + fmt::Debug {
    /// The sequence number of the last entry, or `None` for an empty log.
    fn last_seq(&self) -> Option<Seq>;

    /// Appends one entry. Its sequence number is exactly one past
    /// [`ThreadLog::last_seq`]; the thread task guarantees that.
    fn append(&mut self, entry: &ThreadLogEntry) -> Result<(), LogError>;

    /// Appends all entries together or leaves the log unchanged on error.
    fn append_batch(&mut self, entries: &[ThreadLogEntry]) -> Result<(), LogError> {
        match entries {
            [] => Ok(()),
            [entry] => self.append(entry),
            _ => Err(LogError::new("this thread log cannot append a batch")),
        }
    }

    /// The entries after `after`, in order, or all of them for `None`.
    fn read_after(&self, after: Option<Seq>) -> Result<Vec<ThreadLogEntry>, LogError>;

    fn read_entry(&self, seq: Seq) -> Result<Option<ThreadLogEntry>, LogError> {
        Ok(self
            .read_after(Some(Seq(seq.0.saturating_sub(1))))?
            .into_iter()
            .find(|entry| entry.seq == seq))
    }

    fn read_page(&self, after: Option<Seq>, range: ReplayPage) -> Result<ThreadLogPage, LogError> {
        Ok(avcode_storage::page_from_entries(
            &self.read_after(None)?,
            after,
            range,
        ))
    }
}

/// A thread log could not be read or written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogError {
    message: String,
    pub(crate) kind: RejectionKind,
}

impl LogError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            kind: RejectionKind::Storage,
        }
    }
}

impl fmt::Display for LogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for LogError {}

impl From<avcode_storage::StorageError> for LogError {
    fn from(error: avcode_storage::StorageError) -> Self {
        use avcode_storage::StorageError;

        let kind = match error {
            StorageError::ThreadNotFound(_) | StorageError::InvalidParent(_) => {
                RejectionKind::ThreadNotFound
            }
            StorageError::ArchivedParent(_) => RejectionKind::ThreadArchived,
            StorageError::SubtreeTurnRunning(_) => RejectionKind::SubtreeTurnRunning,
            _ => RejectionKind::Storage,
        };
        Self {
            message: error.to_string(),
            kind,
        }
    }
}

/// Keeps every thread log in memory, for as long as the engine runs.
#[derive(Debug, Default)]
pub struct MemoryStore;

impl LogStore for MemoryStore {
    fn open(&self, _thread: &ThreadId) -> Result<Box<dyn ThreadLog>, LogError> {
        Ok(Box::new(MemoryLog::default()))
    }
}

/// A thread log held in memory.
#[derive(Debug, Default)]
pub struct MemoryLog {
    entries: Vec<ThreadLogEntry>,
    turn_boundaries: Vec<(Seq, Option<Seq>)>,
}

impl MemoryLog {
    fn open_turn(&self, through: Seq) -> Option<Seq> {
        let end = self
            .turn_boundaries
            .partition_point(|(seq, _)| *seq <= through);
        self.turn_boundaries[..end]
            .last()
            .and_then(|(_, opens)| *opens)
    }
}

impl ThreadLog for MemoryLog {
    fn read_entry(&self, seq: Seq) -> Result<Option<ThreadLogEntry>, LogError> {
        Ok(seq
            .0
            .checked_sub(1)
            .and_then(|index| usize::try_from(index).ok())
            .and_then(|index| self.entries.get(index))
            .cloned())
    }

    fn read_page(&self, after: Option<Seq>, range: ReplayPage) -> Result<ThreadLogPage, LogError> {
        Ok(avcode_storage::page_from_indexed_entries(
            &self.entries,
            after,
            range,
            |through| self.open_turn(through),
        ))
    }

    fn last_seq(&self) -> Option<Seq> {
        self.entries.last().map(|entry| entry.seq)
    }

    fn append(&mut self, entry: &ThreadLogEntry) -> Result<(), LogError> {
        self.append_batch(std::slice::from_ref(entry))
    }

    fn append_batch(&mut self, entries: &[ThreadLogEntry]) -> Result<(), LogError> {
        let mut expected = self.last_seq().map_or(Seq::FIRST, Seq::next);
        for entry in entries {
            if entry.seq != expected {
                return Err(LogError::new(format!(
                    "entry {} appended where {expected} was expected",
                    entry.seq
                )));
            }
            expected = expected.next();
        }
        self.turn_boundaries
            .extend(entries.iter().filter_map(|entry| {
                if entry.event.opens_turn() {
                    Some((entry.seq, Some(entry.seq)))
                } else if matches!(entry.event, ThreadEvent::TurnEnd { .. }) {
                    Some((entry.seq, None))
                } else {
                    None
                }
            }));
        self.entries.extend_from_slice(entries);
        Ok(())
    }

    fn read_after(&self, after: Option<Seq>) -> Result<Vec<ThreadLogEntry>, LogError> {
        // Entry n sits at index n - 1, because the log starts at 1 without gaps.
        let start = after.map_or(0, |seq| usize::try_from(seq.0).unwrap_or(usize::MAX));
        Ok(self.entries.get(start..).unwrap_or_default().to_vec())
    }
}

pub(crate) fn bounded_harness_id(id: &str) -> bool {
    const MAX_BYTES: usize = 1024;
    if id.len() > MAX_BYTES {
        log::warn!("discarded an oversized harness identifier");
        return false;
    }
    !id.trim().is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(seq: u64) -> ThreadLogEntry {
        ThreadLogEntry {
            seq: Seq(seq),
            time_ms: 0,
            event: ThreadEvent::MessageChunk {
                text: seq.to_string(),
            },
        }
    }

    #[test]
    fn appends_in_order_and_reads_a_tail() {
        let mut log = MemoryLog::default();
        assert_eq!(log.last_seq(), None);
        for seq in 1..=4 {
            log.append(&entry(seq)).unwrap();
        }
        assert_eq!(log.last_seq(), Some(Seq(4)));
        assert_eq!(log.read_after(None).unwrap().len(), 4);
        assert_eq!(
            log.read_after(Some(Seq(2))).unwrap(),
            vec![entry(3), entry(4)]
        );
        assert!(log.read_after(Some(Seq(4))).unwrap().is_empty());
        assert!(log.read_after(Some(Seq(99))).unwrap().is_empty());
    }

    #[test]
    fn refuses_a_gap_or_a_repeat() {
        let mut log = MemoryLog::default();
        assert!(log.append(&entry(2)).is_err());
        log.append(&entry(1)).unwrap();
        assert!(log.append(&entry(1)).is_err());
        assert!(log.append(&entry(3)).is_err());
    }

    #[test]
    fn a_failed_batch_keeps_the_in_memory_log_unchanged() {
        let mut log = MemoryLog::default();
        log.append(&entry(1)).unwrap();
        assert!(log.append_batch(&[entry(2), entry(4)]).is_err());
        assert_eq!(log.read_after(None).unwrap(), vec![entry(1)]);
        log.append_batch(&[entry(2), entry(3)]).unwrap();
        assert_eq!(log.last_seq(), Some(Seq(3)));
    }
}
