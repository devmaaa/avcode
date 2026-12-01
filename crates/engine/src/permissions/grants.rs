//! Thread grants are reconstructed from permission requests and answers.

use std::collections::{HashMap, HashSet};

use avcode_events::{
    PermissionOption, PermissionOptionKind, PermissionOutcome, PermissionResolver, ThreadEvent,
    ThreadLogEntry,
};

#[derive(Default)]
pub(crate) struct ThreadGrants(HashSet<String>);

impl ThreadGrants {
    pub(crate) fn from_log(entries: &[ThreadLogEntry]) -> Self {
        let mut grants = Self::default();
        let mut pending = HashMap::new();
        for entry in entries {
            match &entry.event {
                ThreadEvent::PermissionRequest {
                    id,
                    options,
                    grant: Some(grant),
                    ..
                } => {
                    pending.insert(id, (grant, options));
                }
                ThreadEvent::PermissionResolved { id, outcome, by } => {
                    if let Some((grant, options)) = pending.remove(id)
                        && *by == PermissionResolver::Person
                        && allowed_always(outcome, options)
                    {
                        grants.insert(grant.clone());
                    }
                }
                ThreadEvent::TurnEnd { .. } => pending.clear(),
                _ => {}
            }
        }
        grants
    }

    pub(super) fn insert(&mut self, grant: String) {
        self.0.insert(grant);
    }

    pub(super) fn contains(&self, grant: Option<&str>) -> bool {
        grant.is_some_and(|grant| self.0.contains(grant))
    }
}

fn allowed_always(outcome: &PermissionOutcome, options: &[PermissionOption]) -> bool {
    let PermissionOutcome::Selected { option } = outcome else {
        return false;
    };
    options
        .iter()
        .any(|offered| &offered.id == option && offered.kind == PermissionOptionKind::AllowAlways)
}
