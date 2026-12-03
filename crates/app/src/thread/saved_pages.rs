//! Test support: a saved log read back in pages the way the app reads it,
//! so the live-against-replay checks take every fact a page carries (the
//! missing ranges and the turn still open after its newest entry) from the
//! pages themselves instead of passing them by hand.

use avcode_engine::{LogError, ThreadLog};
use avcode_events::{ReplayPage, Seq, ThreadId, ThreadLogEntry};

use super::{Thread, replay};

/// A saved log that may miss sequence numbers, like a store with
/// unreadable rows. Paging is the engine's own for in-memory logs.
#[derive(Debug, Default)]
pub(super) struct SavedLog {
    entries: Vec<ThreadLogEntry>,
}

impl ThreadLog for SavedLog {
    fn last_seq(&self) -> Option<Seq> {
        self.entries.last().map(|entry| entry.seq)
    }

    fn append(&mut self, entry: &ThreadLogEntry) -> Result<(), LogError> {
        self.entries.push(entry.clone());
        Ok(())
    }

    fn read_after(&self, after: Option<Seq>) -> Result<Vec<ThreadLogEntry>, LogError> {
        Ok(self
            .entries
            .iter()
            .filter(|entry| after.is_none_or(|after| entry.seq > after))
            .cloned()
            .collect())
    }
}

impl SavedLog {
    fn page(&self, before: Option<Seq>, limit: u32) -> avcode_events::ThreadLogPage {
        self.read_page(
            None,
            ReplayPage {
                before,
                limit,
                forward: false,
            },
        )
        .expect("an in-memory log reads")
    }

    /// The thread as Copy builds it: backward pages of `limit` entries
    /// prepended into one window, newest first, then replayed.
    pub(super) fn copied(&self, limit: u32) -> Thread {
        let mut window = replay::Window::default();
        let mut before = None;
        loop {
            let page = self.page(before, limit);
            before = page.older_before;
            window.prepend(page);
            if before.is_none() {
                break;
            }
        }
        let mut thread = Thread::new(ThreadId::new("saved"));
        window.replay(&mut thread);
        thread
    }

    /// The turn the newest page says is still open after its last entry.
    pub(super) fn open_turn(&self) -> Option<Seq> {
        self.page(None, 1).turn_open_after
    }
}
