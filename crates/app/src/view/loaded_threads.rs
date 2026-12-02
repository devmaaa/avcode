//! Keep recent copies and retain only reading anchors for evicted threads.

use std::collections::{HashMap, VecDeque};

use avcode_events::ThreadId;
use gpui_kit::{App, ListOffset};

use super::WorkspaceView;
use crate::composer::editors::Cursor;
use crate::composer::submission::Submission;
use crate::thread_tab::{PageKind, Replay};

/// Maximum number of full thread copies kept by the app.
const LOADED_THREADS: usize = 16;

#[derive(Default)]
pub(super) struct Loaded {
    recent: VecDeque<ThreadId>,
    reading: HashMap<ThreadId, (avcode_events::Seq, ListOffset)>,
    pub(super) submissions: HashMap<ThreadId, Submission>,
    pub(super) draft_cursors: HashMap<ThreadId, Cursor>,
}

impl Loaded {
    fn show(&mut self, id: &ThreadId) -> Option<ThreadId> {
        self.recent.retain(|known| known != id);
        self.recent.push_back(id.clone());
        (self.recent.len() > LOADED_THREADS)
            .then(|| self.recent.pop_front())
            .flatten()
    }

    pub(super) fn forget(&mut self, id: &ThreadId) {
        self.recent.retain(|known| known != id);
        self.reading.remove(id);
        self.submissions.remove(id);
        self.draft_cursors.remove(id);
    }
}

impl WorkspaceView {
    pub(super) fn thread_cache_has_room(&self) -> bool {
        self.tabs.len() < LOADED_THREADS
    }

    pub(super) fn trim_loaded_threads(&mut self, shown: &ThreadId, cx: &App) {
        if let Some(evicted) = self.loaded_threads.show(shown) {
            self.evict(&evicted, cx);
        }
    }

    /// Drops a thread's copy, keeping its reading anchor, a prompt still
    /// waiting for its receipt and its draft cursor.
    fn evict(&mut self, evicted: &ThreadId, cx: &App) {
        let Some(index) = self.tab_index(evicted) else {
            return;
        };
        let tab = &mut self.tabs[index];
        if let Some(anchor) = tab.saved_reading_position() {
            self.loaded_threads.reading.insert(evicted.clone(), anchor);
        }
        if matches!(tab.submission, Submission::Sending { .. }) {
            self.loaded_threads
                .submissions
                .insert(evicted.clone(), std::mem::take(&mut tab.submission));
        }
        let cursor = self
            .conversation
            .editors
            .take(evicted)
            .map(|editor| Cursor::read(editor.read(cx)))
            .or_else(|| tab.draft_cursor.take());
        if let Some(cursor) = cursor {
            self.loaded_threads
                .draft_cursors
                .insert(evicted.clone(), cursor);
        }
        self.unload_tab(evicted);
    }

    pub(super) fn restore_reading_position(&mut self, index: usize) {
        if self.active_index() != Some(index) || self.tabs[index].replay != Replay::Ready {
            return;
        }
        let tab = &mut self.tabs[index];
        let id = tab.info.id.clone();
        let Some(&anchor) = self.loaded_threads.reading.get(&id) else {
            return;
        };
        if tab.restore_reading_position(anchor) || !tab.history.has_older() {
            self.loaded_threads.reading.remove(&id);
        } else if tab.history.retry().is_none() {
            self.request_history(index, PageKind::Older);
        }
    }
}

#[cfg(feature = "snapshots")]
impl WorkspaceView {
    pub(crate) fn snapshot_evict(&mut self, thread: &ThreadId, cx: &App) {
        self.loaded_threads.recent.retain(|known| known != thread);
        self.evict(thread, cx);
    }

    /// Whether an evicted thread's prompt still waits for its receipt.
    pub(crate) fn snapshot_submission_waits(&self, thread: &ThreadId) -> bool {
        self.loaded_threads.submissions.contains_key(thread)
    }

    pub(crate) fn snapshot_saved_draft(&self, thread: &ThreadId) -> String {
        self.conversation.drafts.get(thread).to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_visit_retains_the_selected_thread_and_the_recent_fifteen() {
        let mut loaded = Loaded::default();
        let ids: Vec<_> = (0..=LOADED_THREADS + 1)
            .map(|id| ThreadId::new(id.to_string()))
            .collect();
        for id in &ids[..LOADED_THREADS] {
            assert_eq!(loaded.show(id), None);
        }
        assert_eq!(loaded.show(&ids[0]), None);
        assert_eq!(loaded.show(&ids[16]), Some(ids[1].clone()));
        assert_eq!(loaded.show(&ids[2]), None);
        assert_eq!(loaded.show(&ids[17]), Some(ids[3].clone()));
        assert_eq!(loaded.recent.len(), LOADED_THREADS);
        assert_eq!(loaded.recent.back(), Some(&ids[17]));
        loaded.forget(&ids[17]);
        assert_eq!(loaded.show(&ids[1]), None);
    }
}
