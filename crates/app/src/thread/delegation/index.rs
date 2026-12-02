//! What a thread keeps about its delegations as events arrive, so that
//! drawing reads no history: each well's members, their order once known
//! and their outcome counts; the delegations still running (the waiting
//! line); and what delivery needs (results delivered, wakes in flight or
//! held, results recovered after a restart, wells ready to deliver).
//!
//! Every record read is counted where the records are kept
//! ([`Delegations::records_read`]), so a scan of the history in place of an
//! index shows in the count.

use std::cell::{Ref, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};

use avcode_events::{
    DelegationId, DelegationOutcome as Outcome, DelegationState as State, DelegationWake, TurnId,
    WakeId, WakeState,
};

use super::{CardState, Delegation, Delegations};

/// A Recessed Well's key: the cohort, and the turn its requests came in.
pub(crate) type WellKey = (TurnId, TurnId);

/// One well's members and what is known about them.
#[derive(Debug, Default)]
pub(crate) struct Well {
    /// Members in request order; the first one's item holds the well.
    pub(crate) members: Vec<DelegationId>,
    /// Members that have not settled.
    pub(crate) unfinished: Vec<DelegationId>,
    /// Settled members by outcome, as the parent recorded it.
    pub(crate) done: usize,
    pub(crate) failed: usize,
    pub(crate) quiet: usize,
    order: RefCell<Order>,
}

/// The members in the one order of a cohort, once every member's thread is
/// known; until then it is built again each time it is read.
#[derive(Debug, Default)]
pub(crate) struct Order {
    pub(crate) ids: Vec<DelegationId>,
    pub(crate) at: HashMap<DelegationId, usize>,
    complete: bool,
}

#[derive(Debug, Default)]
pub(super) struct Index {
    pub(super) wells: HashMap<WellKey, Well>,
    pub(super) well_of: HashMap<DelegationId, WellKey>,
    /// Running or stopping delegations, by request position.
    pub(super) live: BTreeMap<usize, DelegationId>,
    pub(super) delivered: HashSet<DelegationId>,
    pub(super) in_flight: usize,
    pub(super) held: HashSet<WakeId>,
    pub(super) recovered: HashSet<DelegationId>,
    /// Wells whose members all settled with a result not yet delivered.
    pub(super) ready: HashSet<WellKey>,
}

impl Well {
    /// The members in the one order: by `key` (a member's thread's creation
    /// time and id), members without one last in request order.
    pub(crate) fn order(
        &self,
        records: &Delegations,
        key: impl Fn(&Delegation) -> Option<(u64, String)>,
    ) -> Ref<'_, Order> {
        if !self.order.borrow().complete || self.order.borrow().ids.len() != self.members.len() {
            let mut keyed: Vec<_> = self
                .members
                .iter()
                .enumerate()
                .map(|(at, id)| (records.get(id).and_then(&key), at, id.clone()))
                .collect();
            let complete = keyed.iter().all(|(key, ..)| key.is_some());
            keyed.sort_by(|a, b| match (&a.0, &b.0) {
                (Some(left), Some(right)) => left.cmp(right),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => a.1.cmp(&b.1),
            });
            let ids: Vec<_> = keyed.into_iter().map(|(_, _, id)| id).collect();
            let at = ids
                .iter()
                .enumerate()
                .map(|(at, id)| (id.clone(), at))
                .collect();
            *self.order.borrow_mut() = Order { ids, at, complete };
        }
        self.order.borrow()
    }

    fn forget_order(&self) {
        self.order.borrow_mut().complete = false;
    }
}

impl Delegations {
    pub(crate) fn well(&self, key: WellKey) -> Option<&Well> {
        self.index.wells.get(&key)
    }

    /// The well `id` belongs to.
    pub(crate) fn well_of(&self, id: &DelegationId) -> Option<WellKey> {
        self.index.well_of.get(id).copied()
    }

    /// A member joined a well, or a member's thread became known.
    pub(super) fn index_member(&mut self, id: &DelegationId, key: WellKey) {
        let well = self.index.wells.entry(key).or_default();
        if !well.members.contains(id) {
            well.members.push(id.clone());
        }
        well.forget_order();
        self.index.well_of.insert(id.clone(), key);
        self.reindex(id);
    }

    pub(super) fn forget_member_order(&self, id: &DelegationId) {
        if let Some(well) = self.well_of(id).and_then(|key| self.index.wells.get(&key)) {
            well.forget_order();
        }
    }

    /// What `id`'s state means for the live line, recovered results and
    /// its well's counts.
    pub(super) fn reindex(&mut self, id: &DelegationId) {
        let Some(card) = self.records.get(id) else {
            return;
        };
        if let Some(at) = card.position {
            let live = card.request.is_some()
                && matches!(card.state, Some(State::Running | State::Stopping));
            if live {
                self.index.live.insert(at, id.clone());
            } else {
                self.index.live.remove(&at);
            }
        }
        let interrupted = matches!(
            &card.state,
            Some(State::Settled { result }) if result.outcome == Outcome::Interrupted
        );
        if interrupted && !self.index.delivered.contains(id) {
            self.index.recovered.insert(id.clone());
        } else {
            self.index.recovered.remove(id);
        }
        if let Some(key) = self.well_of(id) {
            self.recount(key);
        }
    }

    /// A well's counts from its members: work in proportion to the well,
    /// done when one of them changes, never when it is drawn.
    fn recount(&mut self, key: WellKey) {
        let Some(members) = self.index.wells.get(&key).map(|well| well.members.clone()) else {
            return;
        };
        let (mut done, mut failed, mut quiet) = (0, 0, 0);
        let mut unfinished = Vec::new();
        let mut undelivered = false;
        for id in &members {
            let Some(card) = self.records.get(id) else {
                continue;
            };
            match card.settled().then(|| card.card_state(None)) {
                Some(CardState::Done) => done += 1,
                Some(CardState::Failed | CardState::Refused) => failed += 1,
                Some(_) => quiet += 1,
                None => unfinished.push(id.clone()),
            }
            undelivered |= matches!(card.state, Some(State::Settled { .. }))
                && !self.index.delivered.contains(id);
        }
        if unfinished.is_empty() && undelivered {
            self.index.ready.insert(key);
        } else {
            self.index.ready.remove(&key);
        }
        if let Some(well) = self.index.wells.get_mut(&key) {
            (well.done, well.failed, well.quiet) = (done, failed, quiet);
            well.unfinished = unfinished;
        }
    }

    /// Keeps the delivery indexes as a wake is recorded.
    pub(super) fn index_wake(&mut self, previous: Option<&DelegationWake>, wake: &DelegationWake) {
        if previous.is_some_and(|previous| previous.state.in_flight()) {
            self.index.in_flight = self.index.in_flight.saturating_sub(1);
        }
        if wake.state.in_flight() {
            self.index.in_flight += 1;
        }
        if matches!(wake.state, WakeState::Deferred | WakeState::Failed) {
            self.index.held.insert(wake.id.clone());
        } else {
            self.index.held.remove(&wake.id);
        }
        if wake.state == WakeState::Delivered {
            for id in &wake.delegations {
                if self.index.delivered.insert(id.clone()) {
                    self.reindex(id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
