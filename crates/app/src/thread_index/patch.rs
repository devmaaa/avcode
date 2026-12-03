//! A changed summary patched into the projection in place, when the tree
//! and the order stay as they are: the row takes the new summary, its
//! folder's totals and the attention count move by the row's own change.
//! Anything that could move a row, add one or change another row's words
//! asks for the full rebuild instead.

use std::collections::HashMap;
use std::rc::Rc;

use avcode_events::{ThreadId, ThreadSummary};

use super::{Projection, Row, sort_key};
use crate::preferences::Sort;
use crate::sidebar_status::{Status, waiting_count};

/// Where each thread sits, kept with the projection.
#[derive(Debug, Default)]
pub(super) struct Places {
    /// The top-level threads in the list's sort order, and each one's
    /// place there. A child's place among its siblings is its creation
    /// order, which a patch never changes.
    ordered: Vec<Rc<ThreadSummary>>,
    rank: HashMap<ThreadId, usize>,
    sort: Sort,
    archived: bool,
    /// Each thread's index in [`Projection::threads`], for the threads
    /// under a top-level thread (a parent cycle's are left out: where it
    /// comes in depends on the sort).
    pub(super) rows: HashMap<ThreadId, usize>,
    /// How many of each folder's threads take each status, so a patch
    /// moves its folder's totals by the difference.
    pub(super) statuses: HashMap<Option<String>, [usize; 8]>,
}

impl Places {
    pub(super) fn new(roots: &[&Rc<ThreadSummary>], sort: Sort, archived: bool) -> Self {
        let ordered = roots;
        Self {
            ordered: ordered.iter().map(|&thread| Rc::clone(thread)).collect(),
            rank: ordered
                .iter()
                .enumerate()
                .map(|(index, thread)| (thread.info.id.clone(), index))
                .collect(),
            sort,
            archived,
            rows: HashMap::new(),
            statuses: HashMap::new(),
        }
    }

    /// Whether `next` keeps its place: a top-level thread still sorts
    /// between its neighbours; any other keeps its place under its parent.
    fn keeps_order(&self, next: &ThreadSummary) -> bool {
        let Some(&rank) = self.rank.get(&next.info.id) else {
            return true;
        };
        let key = sort_key(next, self.sort);
        let before = rank
            .checked_sub(1)
            .and_then(|index| self.ordered.get(index));
        let after = self.ordered.get(rank + 1);
        before.is_none_or(|before| sort_key(before, self.sort) < key)
            && after.is_none_or(|after| key < sort_key(after, self.sort))
    }
}

/// How many more waiting requests `next` has than `previous`.
pub(crate) fn waiting_change(previous: &ThreadSummary, next: &ThreadSummary) -> isize {
    waiting_count(next) as isize - waiting_count(previous) as isize
}

/// Whether the change from `previous` to `next` leaves every row where it
/// is and every other row's words as they were.
fn same_shape(previous: &ThreadSummary, next: &ThreadSummary) -> bool {
    previous.info == next.info
        && previous.archived == next.archived
        && previous.working_directory == next.working_directory
        && previous.created_at_ms == next.created_at_ms
        && previous.title == next.title
        && previous.title_is_manual == next.title_is_manual
        && previous.delegated_harness == next.delegated_harness
}

impl Projection {
    /// Puts `next` in place of `previous`. `false` when the change could
    /// move or add a row, or the projection is shared: then rebuild.
    pub(crate) fn patch(&mut self, previous: &ThreadSummary, next: &Rc<ThreadSummary>) -> bool {
        if !same_shape(previous, next) {
            return false;
        }
        if next.archived != self.places.archived {
            // Not on this page, before or after.
            return true;
        }
        if !self.places.keeps_order(next) {
            return false;
        }
        let Some(&index) = self.places.rows.get(&next.info.id) else {
            return false;
        };
        let waiting = (
            Status::of(previous) == Status::Waiting,
            Status::of(next) == Status::Waiting,
        );
        if waiting.0 != waiting.1 && self.hidden_by.contains_key(&next.info.id) {
            // A folded parent's mark says whether a child waits.
            return false;
        }
        if let Some(&rank) = self.places.rank.get(&next.info.id)
            && let Some(place) = self.places.ordered.get_mut(rank)
        {
            *place = Rc::clone(next);
        }
        let Some(row) = self.threads.get_mut(index) else {
            return false;
        };
        row.summary = Rc::clone(next);
        row.labels = std::cell::OnceCell::new();
        self.patch_folder(previous, next);
        super::work::patched();
        true
    }

    /// Moves `next`'s folder totals by the row's own change: one status
    /// out of the folder's kept tally and another in, no other row read.
    fn patch_folder(&mut self, previous: &ThreadSummary, next: &ThreadSummary) {
        let Some(key) = self.folders.get(&next.info.id) else {
            return;
        };
        let (Some(statuses), Some(&position)) = (
            self.places.statuses.get_mut(key),
            self.folder_positions.get(key),
        ) else {
            return;
        };
        let (was, now) = (Status::of(previous), Status::of(next));
        statuses[was as usize] = statuses[was as usize].saturating_sub(1);
        statuses[now as usize] += 1;
        let Some(Row::Folder(folder)) = self.visible.get_mut(position) else {
            return;
        };
        let totals = &mut folder.totals;
        totals.waiting = totals
            .waiting
            .saturating_add_signed(waiting_change(previous, next));
        totals.unread =
            (totals.unread + usize::from(next.unread)).saturating_sub(usize::from(previous.unread));
        totals.working = statuses[Status::Working as usize] + statuses[Status::Stopping as usize];
        totals.stalled = statuses[Status::Stalled as usize];
        totals.failed = statuses[Status::Failed as usize];
        totals.interrupted = statuses[Status::Interrupted as usize];
        totals.urgent = STATUSES
            .into_iter()
            .rev()
            .find(|&status| statuses[status as usize] > 0)
            .unwrap_or_default();
    }
}

/// Every status, least urgent first, as [`Status`] orders them.
pub(super) const STATUSES: [Status; 8] = [
    Status::Idle,
    Status::Unread,
    Status::Working,
    Status::Stopping,
    Status::Stalled,
    Status::Interrupted,
    Status::Failed,
    Status::Waiting,
];

/// How many threads of a folder take each status, by `status as usize`.
pub(super) fn tally<'a>(threads: impl Iterator<Item = &'a ThreadSummary>) -> [usize; 8] {
    let mut statuses = [0; 8];
    for thread in threads {
        statuses[Status::of(thread) as usize] += 1;
    }
    statuses
}

#[cfg(test)]
mod tests;
