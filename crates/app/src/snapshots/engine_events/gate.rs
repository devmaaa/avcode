//! Pause a selected entry in the scripted thread’s durable writer.

use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use avcode_engine::{LogError, LogStore, MemoryLog, ThreadLog};
use avcode_events::{Seq, ThreadEvent, ThreadId, ThreadLogEntry};

#[derive(Debug, Clone)]
pub(super) struct Gate {
    entry: Entry,
    fail: bool,
    latch: Arc<(Mutex<bool>, Condvar)>,
}

#[derive(Debug, Clone, Copy)]
enum Entry {
    Prompt(&'static str),
    TurnEnd,
}

impl Entry {
    fn matches(self, entry: &ThreadLogEntry) -> bool {
        match (self, &entry.event) {
            (Self::Prompt(saved), ThreadEvent::UserMessage { text }) => saved == text,
            (Self::TurnEnd, ThreadEvent::TurnEnd { .. }) => true,
            _ => false,
        }
    }
}

impl Gate {
    pub(super) fn new(text: &'static str, fail: bool) -> Self {
        Self {
            entry: Entry::Prompt(text),
            fail,
            latch: Arc::default(),
        }
    }

    pub(super) fn turn_end() -> Self {
        Self {
            entry: Entry::TurnEnd,
            fail: false,
            latch: Arc::default(),
        }
    }

    pub(super) fn release(&self) {
        let (open, changed) = &*self.latch;
        if let Ok(mut open) = open.lock() {
            *open = true;
            changed.notify_all();
        }
    }

    fn save(&self, entries: &[ThreadLogEntry]) -> Result<(), LogError> {
        if !entries.iter().any(|entry| self.entry.matches(entry)) {
            return Ok(());
        }
        let (open, changed) = &*self.latch;
        let open = open
            .lock()
            .map_err(|_| LogError::new("snapshot gate unavailable"))?;
        let (open, _) = changed
            .wait_timeout_while(open, Duration::from_secs(5), |open| !*open)
            .map_err(|_| LogError::new("snapshot gate unavailable"))?;
        if self.fail || !*open {
            return Err(LogError::new("snapshot could not save the entry"));
        }
        Ok(())
    }
}

impl LogStore for Gate {
    fn open(&self, _: &ThreadId) -> Result<Box<dyn ThreadLog>, LogError> {
        Ok(Box::new(Log {
            gate: self.clone(),
            saved: MemoryLog::default(),
        }))
    }
}

#[derive(Debug)]
struct Log {
    gate: Gate,
    saved: MemoryLog,
}

impl ThreadLog for Log {
    fn last_seq(&self) -> Option<Seq> {
        self.saved.last_seq()
    }

    fn append(&mut self, entry: &ThreadLogEntry) -> Result<(), LogError> {
        self.append_batch(std::slice::from_ref(entry))
    }

    fn append_batch(&mut self, entries: &[ThreadLogEntry]) -> Result<(), LogError> {
        self.gate.save(entries)?;
        self.saved.append_batch(entries)
    }

    fn read_after(&self, after: Option<Seq>) -> Result<Vec<ThreadLogEntry>, LogError> {
        self.saved.read_after(after)
    }
}
