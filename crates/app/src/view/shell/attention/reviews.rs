//! Loads permission details and orders navigation through waiting threads.

use avcode_events::{Command, ReplayPage, RequestId, ThreadId, ThreadLogPage};
use gpui_kit::{Context, Window};

use super::{Page, WorkspaceView};
use crate::thread_index::activity_key;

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
            .all(|entry| entry.resolved || entry.review.details().is_some())
    }

    pub(in crate::view) fn load_attention_reviews(&mut self) {
        if self.shell.page != Page::Attention || self.conversation.disconnected {
            return;
        }
        self.load_question_previews();
        let next = self
            .shell
            .attention
            .cards
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                (!entry.resolved
                    && !entry.review.unavailable()
                    && entry.review.details().is_none()
                    && entry.review.pending.is_none())
                .then_some(index)
            })
            .collect::<Vec<_>>();
        for index in next {
            let request = self.request_id();
            let entry = &mut self.shell.attention.cards[index];
            entry.review.pending = Some(request);
            let command = Command::ReplayThread {
                thread: entry.key.thread.clone(),
                after: None,
                page: Some(ReplayPage {
                    before: entry.review.before,
                    limit: 256,
                }),
                request: Some(request),
            };
            if !self.send_command(command) {
                break;
            }
        }
    }

    pub(in crate::view) fn attention_review_index(
        &self,
        thread: Option<&ThreadId>,
        request: Option<RequestId>,
    ) -> Option<usize> {
        let request = request?;
        self.shell.attention.cards.iter().position(|entry| {
            entry.review.pending == Some(request)
                && thread.is_none_or(|thread| thread == &entry.key.thread)
        })
    }

    pub(in crate::view) fn receive_attention_review(&mut self, index: usize, page: ThreadLogPage) {
        let entry = &mut self.shell.attention.cards[index];
        if entry.resolved {
            return;
        }
        entry.review.receive(page, &entry.request);
        if entry.review.details().is_some() || entry.review.unavailable() {
            self.shell.attention.reflow_at(index);
        }
        self.load_attention_reviews();
    }

    pub(in crate::view) fn reject_attention_review(
        &mut self,
        thread: Option<&ThreadId>,
        request: RequestId,
    ) -> bool {
        let Some(index) = self.attention_review_index(thread, Some(request)) else {
            return false;
        };
        let entry = &mut self.shell.attention.cards[index];
        if !entry.resolved {
            entry.review.failed();
            self.shell.attention.reflow_at(index);
        }
        true
    }
}
