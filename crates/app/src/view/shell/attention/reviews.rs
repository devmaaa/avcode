//! Loads permission details and orders navigation through waiting threads.

use avcode_events::ThreadId;
use gpui_kit::{App, Context, Window};

use super::{Page, WorkspaceView};
use crate::permission::subject::Review;
use crate::thread_index::activity_key;
use crate::thread_tab::{Replay, ThreadTab};
use crate::view::permissions::Key;

impl WorkspaceView {
    pub(in crate::view::shell) fn open_next_attention(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut waiting: Vec<_> = self
            .shell
            .summaries
            .values()
            .filter(|thread| crate::sidebar_status::waiting_count(thread) > 0)
            .collect();
        waiting.sort_unstable_by(|left, right| {
            (activity_key(left), &left.info.id).cmp(&(activity_key(right), &right.info.id))
        });
        let next = waiting
            .iter()
            .position(|thread| Some(&thread.info.id) == self.active.as_ref())
            .and_then(|index| waiting.get(index + 1))
            .or_else(|| waiting.first());
        if let Some(thread) = next {
            let id = thread.info.id.clone();
            self.select_thread(&id, window, cx);
        } else {
            self.open_page(Page::Attention, window, cx);
        }
    }
}

impl WorkspaceView {
    #[cfg(feature = "snapshots")]
    pub(crate) fn snapshot_attention_reviews_ready(&self) -> bool {
        self.shell
            .attention
            .cards
            .iter()
            .all(|entry| entry.resolved || self.attention_review(&entry.key).is_some())
    }

    pub(in crate::view) fn attention_follows(&self, thread: &ThreadId) -> bool {
        self.shell.page == Page::Attention && self.shell.attention.follows(thread)
    }

    pub(super) fn attention_tab(&self, key: &Key) -> Option<&ThreadTab> {
        self.tab_index(&key.thread).map(|index| &self.tabs[index])
    }

    pub(super) fn attention_review(&self, key: &Key) -> Option<Review> {
        self.attention_tab(key)?.permission_review(&key.permission)
    }

    pub(in crate::view) fn load_attention_reviews(&mut self, cx: &App) {
        if self.shell.page != Page::Attention || self.conversation.disconnected {
            return;
        }
        self.load_question_previews();
        let mut seen = std::collections::HashSet::new();
        let threads = self
            .shell
            .attention
            .visible_keys()
            .filter(|key| seen.insert(key.thread.clone()))
            .map(|key| key.thread.clone())
            .collect::<Vec<_>>();
        for thread in threads {
            let index = match self.tab_index(&thread) {
                Some(index) => index,
                None if self.thread_cache_has_room() => {
                    let Some(index) = self.load_saved_tab(&thread) else {
                        continue;
                    };
                    self.trim_loaded_threads(&thread, cx);
                    index
                }
                None => continue,
            };
            self.recover_thread(index);
            self.load_decision_history(index);
        }
    }

    pub(super) fn attention_review_loading(&self, key: &Key) -> bool {
        self.attention_tab(key)
            .is_some_and(|tab| tab.replay == Replay::Waiting || tab.history.waiting())
    }

    pub(in crate::view) fn attention_needs_older_page(&self, index: usize) -> bool {
        let tab = &self.tabs[index];
        self.attention_follows(&tab.info.id)
            && self.shell.attention.visible_keys().any(|key| {
                key.thread == tab.info.id && tab.permission_needs_history(&key.permission)
            })
    }
}
