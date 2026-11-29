//! Thread logs and where they are kept.
//!
//! The thread log is the truth about a thread: every thread event is numbered,
//! appended here, and only then published. The skeleton keeps logs in memory
//! ([`MemoryStore`]); the SQLite store of phase 1 implements the same two
//! traits.
//!
//! The traits are synchronous on purpose. Only the thread's own task touches
//! its log, appends are small, and a SQLite store can hand writes to a writer
//! thread of its own without changing this interface.

use std::fmt;

use avcode_events::{Seq, ThreadId, ThreadLogEntry};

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

    /// The entries after `after`, in order, or all of them for `None`.
    fn read_after(&self, after: Option<Seq>) -> Result<Vec<ThreadLogEntry>, LogError>;
}

/// A thread log could not be read or written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogError {
    message: String,
}

impl LogError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for LogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for LogError {}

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
}

impl ThreadLog for MemoryLog {
    fn last_seq(&self) -> Option<Seq> {
        self.entries.last().map(|entry| entry.seq)
    }

    fn append(&mut self, entry: &ThreadLogEntry) -> Result<(), LogError> {
        let expected = self.last_seq().map_or(Seq::FIRST, Seq::next);
        if entry.seq != expected {
            return Err(LogError::new(format!(
                "entry {} appended where {expected} was expected",
                entry.seq
            )));
        }
        self.entries.push(entry.clone());
        Ok(())
    }

    fn read_after(&self, after: Option<Seq>) -> Result<Vec<ThreadLogEntry>, LogError> {
        // Entry n sits at index n - 1, because the log starts at 1 without gaps.
        let start = after.map_or(0, |seq| usize::try_from(seq.0).unwrap_or(usize::MAX));
        Ok(self.entries.get(start..).unwrap_or_default().to_vec())
    }
}

#[cfg(test)]
mod tests {
    use avcode_events::ThreadEvent;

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
        assert_eq!(log.read_after(Some(Seq(2))).unwrap(), vec![entry(3), entry(4)]);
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
}
