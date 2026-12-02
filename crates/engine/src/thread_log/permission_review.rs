//! The latest saved entries that can change a waiting permission review.

use std::collections::HashMap;

use avcode_events::{
    DelegationId, NativeSubagentItem, PermissionId, PermissionOptionKind, Seq, ThreadEvent,
    ThreadLogEntry, ToolCallId,
};

#[derive(Default)]
pub(super) struct Reviews {
    waiting: HashMap<PermissionId, Review>,
    delegations: HashMap<ToolCallId, DelegationId>,
}

struct Review {
    tool: ToolCallId,
    owner: Option<String>,
    delegation: Option<DelegationId>,
    grant: Option<String>,
    receives_grant: bool,
    last_grant_change: Seq,
    requested: Seq,
    latest: Seq,
}

impl Reviews {
    pub(super) fn observe_entries(&mut self, entries: &[ThreadLogEntry]) {
        let mut entries = entries.iter().peekable();
        while let Some(entry) = entries.next() {
            if matches!((&entry.event, entries.peek().map(|next| &next.event)),
                (ThreadEvent::PermissionRequest { id, .. },
                Some(ThreadEvent::PermissionResolved { id: next, .. })) if id == next)
            {
                entries.next();
            } else {
                self.observe(entry);
            }
        }
    }

    pub(super) fn observe(&mut self, entry: &ThreadLogEntry) {
        let seq = entry.seq;
        match &entry.event {
            ThreadEvent::DelegationRequested(request) => {
                self.delegations
                    .insert(request.tool_call.clone(), request.id.clone());
            }
            ThreadEvent::PermissionRequest {
                id,
                tool_call,
                options,
                grant,
                subagent,
                ..
            } => {
                let receives_grant = grant.is_some()
                    && options
                        .iter()
                        .any(|option| option.kind == PermissionOptionKind::AllowOnce);
                if receives_grant {
                    self.grant_changed(grant.as_deref(), seq);
                }
                self.waiting.insert(
                    id.clone(),
                    Review {
                        tool: tool_call.clone(),
                        owner: subagent.clone(),
                        delegation: self
                            .delegations
                            .get(tool_call)
                            .cloned()
                            .filter(|_| subagent.is_none()),
                        grant: grant.clone(),
                        receives_grant,
                        last_grant_change: seq,
                        requested: seq,
                        latest: seq,
                    },
                );
                return;
            }
            ThreadEvent::PermissionResolved { id, .. } => {
                if let Some(review) = self
                    .waiting
                    .remove(id)
                    .filter(|review| review.receives_grant)
                {
                    self.grant_changed(review.grant.as_deref(), seq);
                }
                return;
            }
            ThreadEvent::TurnEnd { .. } => {
                *self = Self::default();
                return;
            }
            _ => {}
        }
        for review in self.waiting.values_mut() {
            if review.concerns(&entry.event) {
                review.latest = seq;
                if let ThreadEvent::DelegationRequested(request) = &entry.event {
                    review.delegation = Some(request.id.clone());
                }
            }
        }
    }

    fn grant_changed(&mut self, grant: Option<&str>, seq: Seq) {
        if let Some(grant) = grant {
            for review in self
                .waiting
                .values_mut()
                .filter(|review| review.grant.as_deref() == Some(grant))
            {
                review.last_grant_change = seq;
            }
        }
    }

    pub(super) fn current(
        &self,
        id: &PermissionId,
        reviewed_through: Option<Seq>,
        granting: bool,
    ) -> bool {
        self.waiting.get(id).is_some_and(|review| {
            let reviewed = reviewed_through.unwrap_or(review.requested);
            reviewed >= review.latest && (!granting || reviewed >= review.last_grant_change)
        })
    }
}

impl Review {
    fn concerns(&self, event: &ThreadEvent) -> bool {
        match event {
            ThreadEvent::ToolCall(call) => self.root_tool(&call.id),
            ThreadEvent::ToolCallUpdate(update) => self.root_tool(&update.id),
            ThreadEvent::ProposedPlanChunk { id, .. } => self.root_tool(id),
            ThreadEvent::NativeSubagentEntry { id, item, .. } => self.native_entry(id, item),
            ThreadEvent::Subagent { id, .. } | ThreadEvent::NativeTimelineGap { id, .. } => {
                id.is_empty() || self.owner.as_ref() == Some(id)
            }
            ThreadEvent::DelegationRequested(request) => self.root_tool(&request.tool_call),
            ThreadEvent::DelegatedThreadLinked(link) => {
                self.delegation.as_ref() == Some(&link.delegation)
            }
            ThreadEvent::DelegationChanged { delegation, .. } => {
                self.delegation.as_ref() == Some(delegation)
            }
            ThreadEvent::PermissionModeChanged { .. } => self.delegation.is_some(),
            ThreadEvent::Unknown
            | ThreadEvent::LogEntryUnreadable
            | ThreadEvent::LogEntryTooLarge { .. }
            | ThreadEvent::HarnessSessionReset => true,
            _ => false,
        }
    }

    fn root_tool(&self, tool: &ToolCallId) -> bool {
        self.owner.is_none() && &self.tool == tool
    }

    fn native_entry(&self, owner: &str, item: &NativeSubagentItem) -> bool {
        if !owner.is_empty() && self.owner.as_deref() != Some(owner) {
            return false;
        }
        match item {
            NativeSubagentItem::ToolCall(call) => call.id == self.tool,
            NativeSubagentItem::ToolCallUpdate(update) => update.id == self.tool,
            NativeSubagentItem::ProposedPlanChunk { id, .. } => id == &self.tool,
            NativeSubagentItem::Unknown => true,
            _ => false,
        }
    }
}
