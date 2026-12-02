//! Waiting requests are listed by the engine, independently of both history windows.

use std::collections::HashMap;

use avcode_events::{
    NativeSubagentItem, PendingPermissionSummary, PendingQuestionSummary, PermissionId, RequestId,
    Seq, ThreadEvent, ThreadLogEntry, ThreadSummary,
};

use super::{ThreadTab, permissions::ReviewCache};
use crate::thread::{Thread, questions::DecisionId};

#[derive(Default)]
pub(crate) struct Decisions {
    order: Vec<DecisionId>,
    permissions: Vec<PendingPermissionSummary>,
    questions: Vec<PendingQuestionSummary>,
    #[cfg(feature = "snapshots")]
    pub(crate) inspected: usize,
    pub(super) reviews: HashMap<PermissionId, PermissionEvidence>,
}

pub(super) enum PermissionEvidence {
    Loading {
        request: RequestId,
        retried: bool,
    },
    Unavailable {
        retry: bool,
    },
    Ready {
        copy: Box<Thread>,
        version: Option<Seq>,
        other_waiting: usize,
        review: ReviewCache,
        retried: bool,
        scope_start: Seq,
    },
}

impl Decisions {
    pub(crate) fn update(&mut self, summary: &ThreadSummary) {
        if self.permissions == summary.pending_permissions
            && self.questions == summary.pending_questions
        {
            return;
        }
        #[cfg(feature = "snapshots")]
        {
            self.inspected += summary.pending_permissions.len() + summary.pending_questions.len();
        }
        let mut order: Vec<_> = summary
            .pending_permissions
            .iter()
            .map(|request| (request.seq, DecisionId::Permission(request.id.clone())))
            .chain(
                summary
                    .pending_questions
                    .iter()
                    .map(|request| (request.seq, DecisionId::Question(request.id.clone()))),
            )
            .collect();
        order.sort_by_key(|(seq, _)| *seq);
        self.order = order.into_iter().map(|(_, id)| id).collect();
        self.reviews.retain(|id, _| {
            summary.pending_permissions.iter().any(|request| {
                &request.id == id
                    && self
                        .permissions
                        .iter()
                        .any(|previous| previous.id == request.id && previous.seq == request.seq)
            })
        });
        self.permissions.clone_from(&summary.pending_permissions);
        self.questions.clone_from(&summary.pending_questions);
    }

    pub(crate) fn order(&self) -> &[DecisionId] {
        &self.order
    }

    pub(crate) fn position(&self, id: &DecisionId) -> Option<usize> {
        self.order.iter().position(|pending| pending == id)
    }

    pub(crate) fn permission(&self, id: &PermissionId) -> Option<&PendingPermissionSummary> {
        self.permissions.iter().find(|request| &request.id == id)
    }

    pub(crate) fn loading(&self, id: &PermissionId) -> bool {
        matches!(
            self.reviews.get(id),
            Some(PermissionEvidence::Loading { .. })
        )
    }
}

impl ThreadTab {
    #[cfg(feature = "snapshots")]
    pub(crate) fn permission_read_finished(&self, id: &PermissionId) -> bool {
        matches!(
            self.decisions.reviews.get(id),
            Some(PermissionEvidence::Ready { .. } | PermissionEvidence::Unavailable { .. })
        )
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn snapshot_permission_read(&self, id: &PermissionId) -> Option<RequestId> {
        match self.decisions.reviews.get(id)? {
            PermissionEvidence::Loading { request, .. } => Some(*request),
            _ => None,
        }
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn snapshot_review(&mut self, id: &PermissionId, entries: &[ThreadLogEntry]) {
        let copy = Thread::permission_evidence(self.info.id.clone(), entries);
        let other_waiting = match copy.pending_permission(id) {
            Some(crate::thread::Item::Permission {
                grant: Some(grant), ..
            }) => copy.other_requests_for_grant(id, grant),
            _ => 0,
        };
        self.decisions.reviews.insert(
            id.clone(),
            PermissionEvidence::Ready {
                version: copy.last_seq(),
                copy: Box::new(copy),
                other_waiting,
                review: ReviewCache::default(),
                retried: false,
                scope_start: Seq::FIRST,
            },
        );
    }

    pub(crate) fn begin_permission_read(&mut self, id: &PermissionId, request: RequestId) {
        let retried = self.permission_read_failed(id);
        self.decisions
            .reviews
            .insert(id.clone(), PermissionEvidence::Loading { request, retried });
    }

    pub(crate) fn permission_read_needed(&self, id: &PermissionId) -> Option<Seq> {
        match self.decisions.reviews.get(id) {
            None | Some(PermissionEvidence::Unavailable { retry: true }) => {
                self.decisions.permission(id).map(|pending| pending.seq)
            }
            _ => None,
        }
    }

    pub(crate) fn permission_read_failed(&self, id: &PermissionId) -> bool {
        matches!(
            self.decisions.reviews.get(id),
            Some(PermissionEvidence::Unavailable { .. })
        )
    }

    pub(crate) fn retry_permission_read(&mut self, id: &PermissionId) {
        if self.permission_read_failed(id) {
            self.decisions.reviews.remove(id);
            self.permission_inputs.remove(id);
        }
    }

    pub(crate) fn reject_permission_original(&mut self, id: &PermissionId) {
        if let Some(PermissionEvidence::Ready { retried, .. }) = self.decisions.reviews.get(id) {
            self.decisions.reviews.insert(
                id.clone(),
                PermissionEvidence::Unavailable { retry: !*retried },
            );
        }
        self.permission_inputs.remove(id);
    }

    pub(crate) fn reject_permission_read(&mut self, request: RequestId) -> bool {
        for evidence in self.decisions.reviews.values_mut() {
            if let PermissionEvidence::Loading {
                request: awaiting,
                retried,
            } = evidence
                && *awaiting == request
            {
                *evidence = PermissionEvidence::Unavailable { retry: !*retried };
                return true;
            }
        }
        false
    }

    pub(crate) fn accept_permission_read(
        &mut self,
        (id, seq, request, scope_start): (&PermissionId, Seq, RequestId, Seq),
        version: Option<Seq>,
        other_waiting: usize,
        entries: &[ThreadLogEntry],
    ) -> bool {
        let Some(PermissionEvidence::Loading {
            request: awaiting,
            retried,
        }) = self.decisions.reviews.get(id)
        else {
            return false;
        };
        if self
            .decisions
            .permission(id)
            .is_none_or(|pending| pending.seq != seq)
            || *awaiting != request
        {
            return false;
        }
        let expected = entries.iter().any(|entry| {
            entry.seq == seq && matches!(&entry.event, ThreadEvent::PermissionRequest { id: saved, .. } if saved == id)
        });
        let evidence = if expected && scope_start <= seq {
            let first = entries.partition_point(|entry| entry.seq < scope_start);
            let copy = Thread::permission_evidence(self.info.id.clone(), &entries[first..]);
            PermissionEvidence::Ready {
                copy: Box::new(copy),
                version,
                other_waiting,
                review: ReviewCache::default(),
                retried: *retried,
                scope_start,
            }
        } else {
            return self.reject_permission_read(request);
        };
        self.decisions.reviews.insert(id.clone(), evidence);
        true
    }

    pub(crate) fn observe_permission_changes(&mut self, entries: &[ThreadLogEntry]) -> bool {
        let mut changed = false;
        let decisions = &mut self.decisions;
        decisions.reviews.retain(|id, _| {
            let Some(pending) = decisions
                .permissions
                .iter()
                .find(|pending| &pending.id == id)
            else {
                return false;
            };
            let stale = entries
                .iter()
                .any(|entry| entry.seq >= pending.seq && concerns(pending, &entry.event));
            changed |= stale;
            !stale
        });
        if changed {
            self.permission_inputs
                .retain(|id, _| self.decisions.reviews.contains_key(id));
        }
        changed
    }

    pub(crate) fn invalidate_permission_reads(&mut self) {
        self.decisions.reviews.clear();
        self.permission_inputs.clear();
        self.conversation.presented.set(None);
    }

    pub(crate) fn update_waiting(&mut self, summary: &ThreadSummary) {
        self.decisions.update(summary);
        self.permission_inputs
            .retain(|id, _| self.decisions.reviews.contains_key(id));
    }
}

fn concerns(pending: &PendingPermissionSummary, event: &ThreadEvent) -> bool {
    let root = pending.subagent.is_none();
    let tool = &pending.tool_call;
    match event {
        ThreadEvent::ToolCall(call) => root && &call.id == tool,
        ThreadEvent::ToolCallUpdate(update) => root && &update.id == tool,
        ThreadEvent::ProposedPlanChunk { id, .. } => root && id == tool,
        ThreadEvent::NativeSubagentEntry { id, item, .. } => {
            let owner = pending.subagent.as_ref() == Some(id);
            match item {
                NativeSubagentItem::ToolCall(call) => owner && &call.id == tool,
                NativeSubagentItem::ToolCallUpdate(update) => owner && &update.id == tool,
                NativeSubagentItem::ProposedPlanChunk { id, .. } => owner && id == tool,
                NativeSubagentItem::Unknown => owner || id.is_empty(),
                _ => false,
            }
        }
        ThreadEvent::Subagent { id, .. } | ThreadEvent::NativeTimelineGap { id, .. } => {
            id.is_empty() || pending.subagent.as_ref() == Some(id)
        }
        ThreadEvent::DelegationRequested(request) => root && &request.tool_call == tool,
        ThreadEvent::DelegatedThreadLinked(_)
        | ThreadEvent::DelegationChanged { .. }
        | ThreadEvent::PermissionModeChanged { .. }
        | ThreadEvent::PermissionRequest { .. }
        | ThreadEvent::PermissionResolved { .. }
        | ThreadEvent::Unknown
        | ThreadEvent::LogEntryUnreadable
        | ThreadEvent::LogEntryTooLarge { .. }
        | ThreadEvent::HarnessSessionReset => true,
        _ => false,
    }
}
