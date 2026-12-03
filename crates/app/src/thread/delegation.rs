//! Delegations as seen in one thread's numbered log.

use std::collections::HashMap;

use avcode_events::{
    DelegationId, DelegationLink, DelegationRequest, DelegationState, DelegationWake,
    EngineMessageSource, PermissionMode, ThreadEvent, ThreadId, ToolCallId, WakeId,
};

use super::{Applied, Item, Thread};
use crate::thread_index::counted::Counted;

pub(crate) mod index;
mod presentation;
pub(crate) mod state;
pub(crate) mod wake;
pub(crate) use presentation::{CardState, refusal};

#[derive(Debug, Default)]
pub(crate) struct Delegations {
    records: Counted<DelegationId, Delegation>,
    by_tool: HashMap<ToolCallId, DelegationId>,
    by_child: HashMap<ThreadId, DelegationId>,
    order: Vec<DelegationId>,
    wakes: HashMap<WakeId, DelegationWake>,
    /// What drawing reads instead of the history ([`index`]).
    index: index::Index,
    pub(crate) assignment_parent: Option<ThreadId>,
}

#[derive(Debug, Default)]
pub(crate) struct Delegation {
    pub(crate) request: Option<DelegationRequest>,
    pub(crate) link: Option<DelegationLink>,
    pub(crate) state: Option<DelegationState>,
    pub(crate) parent_mode: PermissionMode,
    pub(crate) stopped_by_parent: bool,
    pub(crate) item: Option<usize>,
    /// Where the request stands in the thread's order of requests.
    position: Option<usize>,
    requested_at: u64,
    settled_at: Option<u64>,
}

impl Delegations {
    pub(crate) fn get(&self, id: &DelegationId) -> Option<&Delegation> {
        self.records.get(id)
    }

    /// Records handed out since start, by any path: a scan of the history
    /// in place of an index shows here.
    #[cfg(any(test, feature = "snapshots"))]
    pub(crate) fn records_read(&self) -> usize {
        self.records.reads()
    }

    pub(crate) fn for_tool(&self, id: &ToolCallId) -> Option<&Delegation> {
        self.get(self.by_tool.get(id)?)
    }

    pub(crate) fn for_child(&self, id: &ThreadId) -> Option<&Delegation> {
        self.get(self.by_child.get(id)?)
    }

    pub(crate) fn wake(&self, id: &WakeId) -> Option<&DelegationWake> {
        self.wakes.get(id)
    }

    #[cfg(any(test, feature = "snapshots"))]
    pub(crate) fn ordered(&self) -> impl Iterator<Item = (&DelegationId, &Delegation)> {
        self.order.iter().filter_map(|id| Some((id, self.get(id)?)))
    }

    fn request(
        &mut self,
        request: &DelegationRequest,
        item: usize,
        time: u64,
        parent_mode: PermissionMode,
    ) -> Applied {
        let card = self.records.entry(request.id.clone()).or_default();
        if card.request.is_some() {
            return card.changed();
        }
        let prior = card.item.replace(item);
        let item = prior.unwrap_or(item);
        card.item = Some(item);
        card.request = Some(request.clone());
        card.requested_at = time;
        card.parent_mode = parent_mode;
        self.by_tool
            .insert(request.tool_call.clone(), request.id.clone());
        if prior.is_none() {
            card.position = Some(self.order.len());
            self.order.push(request.id.clone());
        }
        self.index_member(&request.id, (request.cohort, request.turn));
        Applied::Changed(item)
    }

    fn link(&mut self, link: &DelegationLink) -> Applied {
        let card = self.records.entry(link.delegation.clone()).or_default();
        self.by_child
            .insert(link.child.clone(), link.delegation.clone());
        card.link = Some(link.clone());
        let changed = card.changed();
        self.forget_member_order(&link.delegation);
        changed
    }

    fn change(&mut self, id: &DelegationId, state: &DelegationState, time: u64) -> Applied {
        let card = self.records.entry(id.clone()).or_default();
        if card.settled() || card.state.as_ref() == Some(state) {
            return Applied::Skipped;
        }
        if state == &DelegationState::Unknown
            || (card.state == Some(DelegationState::Stopping) && !terminal(state))
            || (card.state == Some(DelegationState::Running)
                && *state == DelegationState::AwaitingPermission)
        {
            return Applied::Skipped;
        }
        if terminal(state) {
            card.settled_at = Some(time);
        }
        card.state = Some(state.clone());
        let changed = card.changed();
        self.reindex(id);
        changed
    }

    fn stop(&mut self) {
        for card in self.records.values_mut() {
            if card.state == Some(DelegationState::Running) {
                card.stopped_by_parent = true;
            }
        }
    }

    fn record_wake(&mut self, wake: &DelegationWake) {
        if !self.wakes.get(&wake.id).is_some_and(|prior| {
            prior.state == avcode_events::WakeState::Delivered
                || (prior.state == avcode_events::WakeState::Deferred
                    && wake.state == avcode_events::WakeState::Claimed)
        }) {
            let previous = self.wakes.insert(wake.id.clone(), wake.clone());
            self.index_wake(previous.as_ref(), wake);
        }
    }
}

impl Delegation {
    fn changed(&self) -> Applied {
        self.item.map_or(Applied::Other, Applied::Changed)
    }

    pub(crate) fn settled(&self) -> bool {
        self.state.as_ref().is_some_and(terminal)
    }

    pub(crate) fn elapsed(&self, now: u64) -> u64 {
        self.settled_at
            .unwrap_or(now)
            .saturating_sub(self.requested_at)
    }
}

fn terminal(state: &DelegationState) -> bool {
    matches!(
        state,
        DelegationState::Settled { .. } | DelegationState::Rejected { .. }
    )
}

impl Thread {
    fn change_delegation(
        &mut self,
        id: &DelegationId,
        state: &DelegationState,
        time: u64,
    ) -> Applied {
        let applied = self.delegations.change(id, state, time);
        if !matches!(state, DelegationState::Rejected { .. }) || applied != Applied::Other {
            return applied;
        }
        let card = self.delegations.records.entry(id.clone()).or_default();
        card.item = Some(self.items.len());
        card.parent_mode = self.mode.effective;
        self.delegations.order.push(id.clone());
        self.push(Item::Delegation(id.clone()))
    }

    pub(super) fn apply_delegation(&mut self, event: &ThreadEvent, time: u64) -> Option<Applied> {
        Some(match event {
            ThreadEvent::EngineMessage { text, source } => {
                if let EngineMessageSource::DelegatedAssignment { parent, .. } = source {
                    self.delegations.assignment_parent = Some(parent.clone());
                }
                self.open_turn(Item::Engine {
                    text: text.clone(),
                    source: source.clone(),
                })
            }
            ThreadEvent::DelegationRequested(request) => {
                let index = self.items.len();
                let applied = self
                    .delegations
                    .request(request, index, time, self.mode.effective);
                if applied == Applied::Changed(index) {
                    self.push(Item::Delegation(request.id.clone()));
                }
                applied
            }
            ThreadEvent::DelegatedThreadLinked(link) => self.delegations.link(link),
            ThreadEvent::DelegationChanged { delegation, state } => {
                self.change_delegation(delegation, state, time)
            }
            ThreadEvent::DelegationWakeChanged(wake) => {
                self.delegations.record_wake(wake);
                self.wake_items
                    .get(&wake.id)
                    .copied()
                    .map_or(Applied::Other, Applied::Changed)
            }
            ThreadEvent::SubtreeStopRequested => {
                self.delegations.stop();
                Applied::Other
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests;
