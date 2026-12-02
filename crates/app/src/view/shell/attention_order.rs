//! The arrival order and the layout reservation for resolved requests.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Instant,
};

use avcode_events::{PendingPermissionSummary, ThreadId, ThreadSummary};

use crate::permission::allow_rule::Presented;
use crate::view::permissions::{DecisionKey, Key, SETTLING_TIME};

#[derive(Default)]
pub(in crate::view) struct Order {
    pub(super) cards: Vec<Entry>,
    pub(super) viewport: Rc<RefCell<Vec<DecisionKey>>>,
    open: bool,
}

pub(super) struct Entry {
    pub(super) key: Key,
    pub(super) thread: Rc<ThreadSummary>,
    pub(super) request: PendingPermissionSummary,
    pub(super) shown: Rc<Cell<Option<Instant>>>,
    pub(super) resolved: bool,
    pub(super) expanded: bool,
    /// What the page last drew of the review: the permission rule's
    /// "shown" fact.
    pub(super) presented: Rc<Cell<Option<Presented>>>,
    pub(super) review_visible: Rc<Cell<bool>>,
    pub(super) last_review: RefCell<Option<Rc<crate::permission::subject::Review>>>,
    pub(super) review_scroll: crate::permission::scroll::ReviewScroll,
    pub(super) answer_bounds: Rc<Cell<Option<gpui_kit::Bounds<gpui_kit::Pixels>>>>,
    discard_at: Option<Instant>,
}

impl Order {
    pub(super) fn observe(&mut self, summary: &Rc<ThreadSummary>, open: bool) {
        let thread = &summary.info.id;
        for entry in self
            .cards
            .iter_mut()
            .filter(|entry| &entry.key.thread == thread)
        {
            if !summary
                .pending_permissions
                .iter()
                .any(|request| request.id == entry.key.permission)
            {
                entry.resolved = true;
            }
        }
        for request in &summary.pending_permissions {
            let key = Key::new(thread, &request.id);
            if self.cards.iter().any(|entry| entry.key == key) {
                continue;
            }
            self.cards.push(Entry {
                key,
                thread: Rc::clone(summary),
                request: request.clone(),
                shown: Rc::default(),
                resolved: false,
                expanded: false,
                presented: Rc::default(),
                review_visible: Rc::default(),
                last_review: RefCell::default(),
                review_scroll: Default::default(),
                answer_bounds: Rc::default(),
                discard_at: None,
            });
        }
        if !open {
            self.cards.retain(|entry| !entry.resolved);
        }
    }

    pub(super) fn remove_thread(&mut self, thread: &ThreadId) {
        for entry in self
            .cards
            .iter_mut()
            .filter(|entry| &entry.key.thread == thread)
        {
            entry.resolved = true;
        }
    }

    pub(in crate::view) fn present(&mut self, open: bool, now: Instant) -> Option<Instant> {
        if !std::mem::replace(&mut self.open, open) && !open {
            return None;
        }
        if !open {
            self.viewport.borrow_mut().clear();
        }
        let mut moved = false;
        let mut deadline = None;
        self.cards.retain_mut(|entry| {
            if entry.resolved {
                let discard = *entry.discard_at.get_or_insert(now + SETTLING_TIME);
                if !open || entry.shown.get().is_none() || now >= discard {
                    moved = true;
                    return false;
                }
                deadline = Some(deadline.map_or(discard, |time: Instant| time.min(discard)));
            } else if !open {
                entry.shown.set(None);
                entry.presented.set(None);
                entry.answer_bounds.set(None);
                entry.review_visible.set(false);
                entry.last_review.take();
                entry.review_scroll.hide();
            } else if moved || entry.shown.get().is_none() {
                entry.shown.set(Some(now));
            }
            if let Some(settle) = entry
                .shown
                .get()
                .map(|shown| shown + SETTLING_TIME)
                .filter(|&time| time > now)
            {
                deadline = Some(deadline.map_or(settle, |time| time.min(settle)));
            }
            true
        });
        deadline
    }

    /// Since when the card has been shown, while it can be answered. A
    /// card whose details are still loading or could not be read can be
    /// refused; the permission rule keeps it from being allowed.
    pub(in crate::view) fn answerable(&self, key: &Key) -> Option<Instant> {
        let entry = self.cards.iter().find(|entry| &entry.key == key)?;
        (!entry.resolved).then(|| entry.shown.get()).flatten()
    }

    pub(in crate::view) fn follows(&self, thread: &ThreadId) -> bool {
        self.cards
            .iter()
            .any(|entry| &entry.key.thread == thread && !entry.resolved)
    }

    pub(in crate::view) fn presented(&self, key: &Key) -> Option<Presented> {
        self.cards
            .iter()
            .find(|entry| &entry.key == key)?
            .presented
            .get()
    }

    pub(in crate::view) fn clear_presentation(&self, key: &Key) {
        if let Some(entry) = self.cards.iter().find(|entry| &entry.key == key) {
            entry.presented.set(None);
        }
    }

    pub(in crate::view) fn review_deadline(&self, now: Instant) -> Option<Instant> {
        self.cards
            .iter()
            .filter(|entry| !entry.resolved)
            .filter_map(|entry| entry.presented.get()?.ready_at())
            .filter(|time| *time > now)
            .min()
    }

    pub(in crate::view) fn visible_keys(&self) -> impl Iterator<Item = &Key> {
        self.cards
            .iter()
            .filter(|entry| !entry.resolved)
            .map(|entry| &entry.key)
    }

    pub(in crate::view) fn next_after(&self, key: &Key) -> Option<&Key> {
        let at = self.cards.iter().position(|entry| &entry.key == key)?;
        self.cards[at + 1..]
            .iter()
            .chain(self.cards[..at].iter())
            .find(|entry| !entry.resolved)
            .map(|entry| &entry.key)
    }

    pub(in crate::view) fn toggle_target(&mut self, key: &Key) {
        if let Some(index) = self
            .cards
            .iter()
            .position(|entry| entry.key == *key && !entry.resolved)
        {
            let entry = &mut self.cards[index];
            entry.expanded = !entry.expanded;
            entry.review_scroll.hide();
            self.reflow_at(index);
        }
    }

    pub(super) fn reflow_at(&mut self, index: usize) {
        for entry in &mut self.cards[index..] {
            if !entry.resolved {
                entry.shown.set(None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use avcode_events::{DriverSpec, PermissionId, Seq, ThreadInfo, ToolCallId};

    fn summary(id: &str, requests: &[&str]) -> Rc<ThreadSummary> {
        let mut summary = ThreadSummary::new(
            ThreadInfo {
                id: ThreadId::new(id),
                parent: None,
                driver: DriverSpec::Scripted {
                    script: "permission".into(),
                },
            },
            id.into(),
            0,
        );
        summary.pending_permissions = requests
            .iter()
            .enumerate()
            .map(|(index, &id)| PendingPermissionSummary {
                id: PermissionId::new(id),
                options: Vec::new(),
                seq: Seq(index as u64 + 1),
                subagent: None,
                title: id.into(),
                tool_call: ToolCallId::new(id),
            })
            .collect();
        Rc::new(summary)
    }

    #[test]
    fn order_is_stable_during_activity_and_resolved_rows_reserve_their_slot() {
        let base = Instant::now();
        let settling = SETTLING_TIME;
        let mut list = Order::default();
        list.observe(&summary("one", &["a"]), true);
        list.observe(&summary("two", &["b"]), true);
        list.present(true, base);
        list.observe(&summary("one", &["a", "c"]), true);
        list.observe(&summary("one", &["c"]), true);
        let resolved = base + settling;
        for (now, expected) in [
            (resolved, vec!["a", "b", "c"]),
            (resolved + settling / 2, vec!["a", "b", "c"]),
            (resolved + settling, vec!["b", "c"]),
        ] {
            list.present(true, now);
            assert_eq!(
                list.cards
                    .iter()
                    .map(|entry| entry.key.permission.0.as_str())
                    .collect::<Vec<_>>(),
                expected
            );
        }
        assert_eq!(list.cards[0].shown.get(), Some(resolved + settling));
        list.present(false, resolved + settling);
        assert_eq!(list.cards[0].shown.get(), None);
    }
}
