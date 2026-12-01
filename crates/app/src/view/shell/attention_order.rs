//! The arrival order and the layout reservation for resolved requests.

use std::{rc::Rc, time::Instant};

use avcode_events::{PendingPermissionSummary, ThreadId, ThreadSummary};

use super::attention_review::Review;
use crate::view::permissions::{Key, SETTLING_TIME};

#[derive(Default)]
pub(in crate::view) struct Order {
    pub(super) cards: Vec<Entry>,
}

pub(super) struct Entry {
    pub(super) key: Key,
    pub(super) thread: Rc<ThreadSummary>,
    pub(super) request: PendingPermissionSummary,
    pub(super) review: Review,
    pub(super) shown: Option<Instant>,
    pub(super) resolved: bool,
    pub(super) expanded: bool,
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
                review: Review::default(),
                shown: None,
                resolved: false,
                expanded: false,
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

    pub(in crate::view) fn refresh_tool(
        &mut self,
        thread: &ThreadId,
        owner: Option<&str>,
        tool: &avcode_events::ToolCallId,
    ) -> bool {
        let mut first = None;
        for (index, entry) in self.cards.iter_mut().enumerate() {
            if !entry.resolved
                && &entry.key.thread == thread
                && &entry.request.tool_call == tool
                && entry.request.subagent.as_deref() == owner
            {
                entry.review = Review::default();
                first.get_or_insert(index);
            }
        }
        if let Some(index) = first {
            self.reflow_at(index);
        }
        first.is_some()
    }

    pub(in crate::view) fn present(&mut self, open: bool, now: Instant) -> Option<Instant> {
        let mut moved = false;
        let mut deadline = None;
        self.cards.retain_mut(|entry| {
            if entry.resolved {
                let discard = *entry.discard_at.get_or_insert(now + SETTLING_TIME);
                if !open || entry.shown.is_none() || now >= discard {
                    moved = true;
                    return false;
                }
                deadline = Some(deadline.map_or(discard, |time: Instant| time.min(discard)));
            } else if !open {
                entry.shown = None;
            } else if moved || entry.shown.is_none() {
                entry.shown = Some(now);
            }
            if let Some(settle) = entry
                .shown
                .map(|shown| shown + SETTLING_TIME)
                .filter(|&time| time > now)
            {
                deadline = Some(deadline.map_or(settle, |time| time.min(settle)));
            }
            true
        });
        deadline
    }

    pub(in crate::view) fn answerable(&self, key: &Key) -> Option<Instant> {
        let entry = self.cards.iter().find(|entry| &entry.key == key)?;
        (!entry.resolved && entry.review.details().is_some())
            .then_some(entry.shown)
            .flatten()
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
            self.cards[index].expanded = !self.cards[index].expanded;
            self.reflow_at(index);
        }
    }

    pub(super) fn reflow_at(&mut self, index: usize) {
        for entry in &mut self.cards[index..] {
            if !entry.resolved {
                entry.shown = None;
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
        assert_eq!(list.cards[0].shown, Some(resolved + settling));
        list.present(false, resolved + settling);
        assert_eq!(list.cards[0].shown, None);
    }
}
