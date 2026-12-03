//! Loads permission details and orders navigation through waiting threads.

use std::{cell::RefCell, rc::Rc};

use avcode_events::ThreadId;
use gpui_kit::{App, Bounds, Context, Pixels, Window};

use super::{Page, WorkspaceView};
use crate::permission::subject::Review;
use crate::thread::questions::DecisionId;
use crate::thread_index::activity_key;
use crate::thread_tab::ThreadTab;
use crate::view::permissions::{DecisionKey, Key};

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
        let viewport = self.shell.attention.viewport.borrow();
        let mut permissions = viewport
            .iter()
            .filter_map(|shown| {
                let DecisionId::Permission(id) = &shown.id else {
                    return None;
                };
                Some(Key::new(&shown.thread, id))
            })
            .peekable();
        if permissions.peek().is_none() {
            return !viewport.is_empty()
                || self
                    .shell
                    .attention
                    .cards
                    .iter()
                    .all(|entry| entry.resolved);
        }
        permissions.all(|key| {
            self.attention_tab(&key)
                .is_some_and(|tab| tab.permission_read_finished(&key.permission))
        })
    }

    pub(in crate::view) fn attention_follows(&self, thread: &ThreadId) -> bool {
        self.shell.page == Page::Attention && self.shell.attention.follows(thread)
    }

    pub(super) fn attention_tab(&self, key: &Key) -> Option<&ThreadTab> {
        self.tab_index(&key.thread).map(|index| &self.tabs[index])
    }

    pub(super) fn attention_review(&self, key: &Key) -> Option<Rc<Review>> {
        self.attention_tab(key)?.permission_review(&key.permission)
    }

    pub(in crate::view) fn load_attention_reviews(&mut self, cx: &App) {
        if self.shell.page != Page::Attention
            || self.conversation.disconnected
            || self.decision_read_in_flight()
        {
            return;
        }
        let visible = self.shell.attention.viewport.borrow().clone();
        for shown in visible {
            match shown.id {
                DecisionId::Permission(id) => {
                    if let Some(index) = self.attention_review_tab(&shown.thread, cx) {
                        self.load_permission_review(index, &id);
                    }
                }
                DecisionId::Question(id) => self.load_question(&shown.thread, &id),
            }
            if self.decision_read_in_flight() {
                break;
            }
        }
    }

    fn attention_review_tab(&mut self, thread: &ThreadId, cx: &App) -> Option<usize> {
        if let Some(index) = self.tab_index(thread) {
            return Some(index);
        }
        if !self.thread_cache_has_room() {
            return None;
        }
        let index = self.load_saved_tab(thread)?;
        self.trim_loaded_threads(thread, cx);
        Some(index)
    }

    pub(super) fn attention_review_loading(&self, key: &Key) -> bool {
        self.attention_tab(key).map_or_else(
            || !self.conversation.disconnected && self.thread_cache_has_room(),
            |tab| tab.decisions.loading(&key.permission),
        )
    }
}

pub(super) fn observe_viewport(
    visible: Rc<RefCell<Vec<DecisionKey>>>,
    cards: Vec<Option<DecisionKey>>,
    cx: &Context<WorkspaceView>,
) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
    let view = cx.weak_entity();
    move |children, window, _| {
        let clip = window.content_mask().bounds;
        // The header is the first child. Every card, including one briefly
        // reserving its old space after resolution, occupies its own slot.
        let next: Vec<_> = cards
            .iter()
            .zip(children.iter().skip(1))
            .filter_map(|(key, bounds)| bounds.intersects(&clip).then(|| key.clone()).flatten())
            .collect();
        if next == *visible.borrow() {
            return;
        }
        visible.replace(next);
        let view = view.clone();
        window.on_next_frame(move |_, cx| {
            let _ = view.update(cx, |view, cx| {
                view.load_attention_reviews(cx);
                cx.notify();
            });
        });
    }
}
