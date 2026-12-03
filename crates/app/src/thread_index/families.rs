//! Delegated children keyed by their parent, kept up to date one summary
//! at a time, so the Agents trigger, the Agents shelf, the sidebar and the
//! Recessed Well read a cohort without scanning every thread.
//!
//! The one order of a cohort's children everywhere: oldest first by
//! creation time, ties by thread id ([`order`]). The engine creates a
//! delegated thread when it starts the request, so this is also the order
//! the agent asked for them.

use std::cmp::Ordering;

use avcode_events::{ThreadId, ThreadSummary};

use super::counted::Counted;
use crate::sidebar_status::Status;

/// Every parent's delegated children.
#[derive(Debug, Default)]
pub(crate) struct Families {
    by_parent: Counted<ThreadId, Family>,
    parent_of: Counted<ThreadId, ThreadId>,
    /// Records touched by updates since start, for the measure code.
    touched: usize,
}

/// One parent's delegated children, in [`order`].
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Family {
    children: Vec<Child>,
    waiting: usize,
}

#[derive(Debug, PartialEq, Eq)]
struct Child {
    created_at_ms: u64,
    id: ThreadId,
    waiting: bool,
}

/// The one order of a cohort's children: oldest first, ties by id.
pub(crate) fn order(left: &ThreadSummary, right: &ThreadSummary) -> Ordering {
    key(left.created_at_ms, &left.info.id).cmp(&key(right.created_at_ms, &right.info.id))
}

fn key(created_at_ms: u64, id: &ThreadId) -> (u64, &ThreadId) {
    (created_at_ms, id)
}

/// Whether a summary belongs in its parent's family: started by a
/// delegation, not archived, with a parent.
fn membership(summary: &ThreadSummary) -> Option<(&ThreadId, Child)> {
    let parent = summary.info.parent.as_ref()?;
    (summary.delegated_harness.is_some() && !summary.archived).then(|| {
        (
            parent,
            Child {
                created_at_ms: summary.created_at_ms,
                id: summary.info.id.clone(),
                waiting: Status::of(summary) == Status::Waiting,
            },
        )
    })
}

impl Families {
    /// Entries the lookups handed out since start: one per keyed lookup,
    /// every entry for a walk.
    #[cfg(feature = "snapshots")]
    pub(crate) fn reads(&self) -> usize {
        self.by_parent.reads() + self.parent_of.reads()
    }

    /// The delegated children of `parent`, or `None` when it has none.
    pub(crate) fn of(&self, parent: &ThreadId) -> Option<&Family> {
        self.by_parent.get(parent)
    }

    /// The parent whose family holds `child`.
    pub(crate) fn parent_of(&self, child: &ThreadId) -> Option<&ThreadId> {
        self.parent_of.get(child)
    }

    /// Records touched by updates, for the measure code: it grows with
    /// summary changes and the size of the changed family, never with the
    /// number of threads.
    #[cfg(test)]
    pub(crate) fn touched(&self) -> usize {
        self.touched
    }

    /// Takes a new or changed summary.
    pub(crate) fn observe(&mut self, summary: &ThreadSummary) {
        let id = &summary.info.id;
        let next = membership(summary);
        if let Some(parent) = self.parent_of.get(id).cloned() {
            let same_place = next.as_ref().is_some_and(|(next_parent, child)| {
                *next_parent == &parent
                    && self
                        .by_parent
                        .get(&parent)
                        .and_then(|family| family.find(child))
                        .is_some()
            });
            if same_place {
                if let Some((_, child)) = next
                    && let Some(family) = self.by_parent.get_mut(&parent)
                {
                    self.touched += 1;
                    family.set_waiting(&child);
                }
                return;
            }
            self.forget(id);
        }
        if let Some((parent, child)) = next {
            let family = self.by_parent.entry(parent.clone()).or_default();
            self.touched += family.children.len().max(1);
            family.insert(child);
            self.parent_of.insert(id.clone(), parent.clone());
        }
    }

    /// Drops a deleted thread.
    pub(crate) fn forget(&mut self, id: &ThreadId) {
        let Some(parent) = self.parent_of.remove(id) else {
            return;
        };
        if let Some(family) = self.by_parent.get_mut(&parent) {
            self.touched += family.children.len();
            family.remove(id);
            if family.children.is_empty() {
                self.by_parent.remove(&parent);
            }
        }
    }

    /// Drops everything, before a new thread list.
    pub(crate) fn clear(&mut self) {
        self.by_parent.clear();
        self.parent_of.clear();
    }
}

impl Family {
    /// The children's ids, in the one order.
    pub(crate) fn children(&self) -> impl ExactSizeIterator<Item = &ThreadId> + Clone {
        self.children.iter().map(|child| &child.id)
    }

    /// How many delegated children there are.
    pub(crate) fn len(&self) -> usize {
        self.children.len()
    }

    /// How many of them wait for the person.
    pub(crate) fn waiting(&self) -> usize {
        self.waiting
    }

    /// Where `child` stands in the one order.
    pub(crate) fn position(&self, child: &ThreadId) -> Option<usize> {
        self.children.iter().position(|known| &known.id == child)
    }

    /// The index `child` sits at, when its order key is unchanged.
    fn find(&self, child: &Child) -> Option<usize> {
        self.children
            .binary_search_by(|known| {
                key(known.created_at_ms, &known.id).cmp(&key(child.created_at_ms, &child.id))
            })
            .ok()
    }

    fn insert(&mut self, child: Child) {
        let at = self.children.partition_point(|known| {
            key(known.created_at_ms, &known.id) < key(child.created_at_ms, &child.id)
        });
        self.waiting += usize::from(child.waiting);
        self.children.insert(at, child);
    }

    fn set_waiting(&mut self, child: &Child) {
        if let Some(index) = self.find(child)
            && let Some(known) = self.children.get_mut(index)
            && known.waiting != child.waiting
        {
            known.waiting = child.waiting;
            if child.waiting {
                self.waiting += 1;
            } else {
                self.waiting = self.waiting.saturating_sub(1);
            }
        }
    }

    fn remove(&mut self, id: &ThreadId) {
        if let Some(index) = self.position(id) {
            let child = self.children.remove(index);
            self.waiting = self.waiting.saturating_sub(usize::from(child.waiting));
        }
    }
}

#[cfg(test)]
mod tests;
