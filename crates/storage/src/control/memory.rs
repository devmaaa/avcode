//! The keyed control state for an in-memory thread log.

use std::collections::HashMap;

use avcode_events::{
    DelegationError, DelegationId, DelegationResult, DelegationState, PermissionId,
    PermissionOptionId, PermissionOutcome, PermissionResolver, Seq, ThreadEvent, ThreadLogEntry,
};

use super::{ControlSummary, NativeOwner, grants, native};

#[derive(Debug, Default)]
pub struct MemoryControl {
    pub summary: ControlSummary,
    pub assignments: HashMap<Seq, DelegationResult>,
    refusals: HashMap<DelegationId, (Seq, DelegationError)>,
    grants: HashMap<String, (Seq, bool)>,
    pending: HashMap<PermissionId, (String, Vec<(PermissionOptionId, bool)>)>,
    owners: HashMap<String, NativeOwner>,
}

impl MemoryControl {
    pub fn has_grant(&self, grant: &str) -> bool {
        self.grants.contains_key(grant)
    }

    pub fn grant_at(&self, grant: &str, opened_through: Option<Seq>) -> bool {
        self.grants
            .get(grant)
            .is_some_and(|&(first, live)| live || Some(first) <= opened_through)
    }

    pub fn owner(&self, scope: Option<Seq>, id: &str) -> NativeOwner {
        if self.summary.session_scope != scope {
            return NativeOwner::default();
        }
        self.owners.get(id).copied().unwrap_or_default()
    }

    pub fn refusal(&self, id: &DelegationId, after: Seq) -> Option<DelegationError> {
        self.refusals
            .get(id)
            .filter(|(seq, _)| *seq > after)
            .map(|(_, error)| error.clone())
    }

    pub fn observe(&mut self, entry: &ThreadLogEntry) {
        if let ThreadEvent::DelegationChanged {
            delegation,
            state: DelegationState::Rejected { error },
        } = &entry.event
        {
            self.refusals
                .insert(delegation.clone(), (entry.seq, error.clone()));
        }
        self.observe_grant(entry);
        if let Ok(Some((id, owner))) =
            native::association(&entry.event, self.summary.turn, |parent| {
                Ok(self.owners.get(parent).and_then(|owner| owner.turn))
            })
            && (owner.turn.is_some() || owner.gap)
        {
            let saved = self.owners.entry(id.to_owned()).or_default();
            saved.turn = saved.turn.or(owner.turn);
            saved.gap |= owner.gap;
        }
        if matches!(entry.event, ThreadEvent::HarnessSessionReset) {
            self.owners.clear();
        }
        self.summary.observe(entry);
    }

    fn observe_grant(&mut self, entry: &ThreadLogEntry) {
        match &entry.event {
            ThreadEvent::PermissionRequest {
                id,
                options,
                grant: Some(grant),
                ..
            } => {
                self.pending
                    .insert(id.clone(), (grant.clone(), grants::offered(options)));
            }
            ThreadEvent::PermissionResolved { id, outcome, by } => {
                if let (
                    Some((grant, alternatives)),
                    PermissionResolver::Person,
                    PermissionOutcome::Selected { option },
                ) = (self.pending.remove(id), by, outcome)
                    && let Some((_, live)) = alternatives
                        .into_iter()
                        .find(|(offered, _)| offered == option)
                {
                    let saved = self.grants.entry(grant).or_insert((entry.seq, live));
                    saved.1 |= live;
                }
            }
            ThreadEvent::TurnEnd { .. } => self.pending.clear(),
            _ => {}
        }
    }
}
