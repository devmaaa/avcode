//! Keep recent copies and retain only reading anchors for evicted threads.

use std::collections::{HashMap, VecDeque};

use avcode_events::ThreadId;
use gpui_kit::{App, ListOffset};

use super::WorkspaceView;
use crate::composer::editors::Cursor;
use crate::composer::submission::Submission;
#[cfg(feature = "snapshots")]
use crate::thread_tab::HistorySize;
use crate::thread_tab::{PageKind, Replay};

/// Maximum number of full thread copies kept by the app.
const LOADED_THREADS: usize = 16;
const LOADED_HISTORY_BYTES: usize = 32 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Loaded {
    recent: VecDeque<ThreadId>,
    reading: HashMap<ThreadId, (avcode_events::Seq, ListOffset)>,
    pub(super) submissions: HashMap<ThreadId, Submission>,
    pub(super) draft_cursors: HashMap<ThreadId, Cursor>,
}

impl Loaded {
    fn show(&mut self, id: &ThreadId) {
        self.recent.retain(|known| known != id);
        self.recent.push_back(id.clone());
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
        self.tabs.len() < LOADED_THREADS && self.history_charge() < LOADED_HISTORY_BYTES
    }

    pub(super) fn trim_loaded_threads(&mut self, shown: &ThreadId, cx: &App) {
        self.loaded_threads.show(shown);
        self.enforce_loaded_history(cx);
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn loaded_history(&self) -> HistorySize {
        let mut size = HistorySize::default();
        for tab in &self.tabs {
            size.add(tab.history.held());
        }
        size
    }

    fn history_charge(&self) -> usize {
        self.tabs
            .iter()
            .map(|tab| {
                let held = tab.history.held();
                // Charge source, reduced payloads, and loaded Find text. The
                // per-entry charge includes item/index and virtual-list storage.
                3 * held.bytes + 1024 * held.entries + tab.tool_review.borrow().held_bytes()
            })
            .sum()
    }

    pub(super) fn enforce_loaded_history(&mut self, cx: &App) {
        while self.tabs.len() > LOADED_THREADS || self.history_charge() > LOADED_HISTORY_BYTES {
            let evicted = self
                .loaded_threads
                .recent
                .iter()
                .find(|id| {
                    self.active.as_ref() != Some(*id)
                        && self.tab_index(id).is_some_and(|index| {
                            let tab = &self.tabs[index];
                            !tab.running()
                                && !tab.opening
                                && !self.summary(id).is_some_and(|summary| {
                                    use avcode_events::ThreadActivity::*;
                                    matches!(
                                        summary.activity,
                                        Running
                                            | Stalled
                                            | WaitingForPermission
                                            | WaitingForQuestion
                                            | WaitingForChildren
                                    )
                                })
                        })
                })
                .cloned();
            let Some(evicted) = evicted else {
                if self.release_offscreen_history() {
                    continue;
                }
                return;
            };
            self.loaded_threads.recent.retain(|id| id != &evicted);
            self.evict(&evicted, cx);
        }
    }

    fn release_offscreen_history(&mut self) -> bool {
        for id in &self.loaded_threads.recent {
            if self.active.as_ref() == Some(id) {
                continue;
            }
            let Some(&index) = self.tab_indices.get(id) else {
                continue;
            };
            let tab = &mut self.tabs[index];
            let anchor = tab.saved_reading_position();
            if tab.release_cached_history() {
                if let Some(anchor) = anchor {
                    self.loaded_threads.reading.insert(id.clone(), anchor);
                }
                return true;
            }
        }
        false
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
        if tab.history.needs_room_after(anchor.0) && tab.history.retry().is_none() {
            self.request_history(index, PageKind::Newer);
            return;
        }
        if tab.restore_reading_position(anchor)
            || tab.history.detached()
            || !tab.history.has_older()
        {
            self.loaded_threads.reading.remove(&id);
        } else if tab.history.retry().is_none() {
            self.request_history(index, PageKind::Around(anchor.0));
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
    fn each_visit_moves_the_selected_thread_to_the_recent_end() {
        let mut loaded = Loaded::default();
        let ids: Vec<_> = (0..=LOADED_THREADS + 1)
            .map(|id| ThreadId::new(id.to_string()))
            .collect();
        for id in &ids[..LOADED_THREADS] {
            loaded.show(id);
        }
        loaded.show(&ids[0]);
        assert_eq!(loaded.recent.len(), LOADED_THREADS);
        assert_eq!(loaded.recent.front(), Some(&ids[1]));
        assert_eq!(loaded.recent.back(), Some(&ids[0]));
        loaded.forget(&ids[0]);
        assert_eq!(loaded.recent.back(), Some(&ids[15]));
    }
}
