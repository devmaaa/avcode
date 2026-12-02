//! What must be recorded when opening a log whose last turn was interrupted.

use avcode_events::{
    NativeTimelineGapReason, PendingPermissionSummary, PendingQuestionSummary, PermissionId,
    PermissionOutcome, PermissionResolver, QuestionId, QuestionOutcome, Seq, StopReason,
    ThreadEvent, ThreadId, ThreadLogEntry, ToolCallId, ToolCallUpdate, ToolStatus,
};
use avcode_storage::{NativeRestartWork, TerminalCheckpoint};

use crate::tool_settlement::OpenTools;
pub(crate) use avcode_storage::UNTITLED;

pub(crate) struct RestartWork<'a> {
    pub(crate) thread: &'a ThreadId,
    pub(crate) native: NativeRestartWork,
    pub(crate) checkpoints: Vec<TerminalCheckpoint>,
}

impl RestartWork<'_> {
    pub(crate) fn is_empty(&self) -> bool {
        self.native.scopes.is_empty() && self.native.tools.is_empty() && self.checkpoints.is_empty()
    }

    pub(crate) fn settle(self, mut tools: OpenTools) -> impl Iterator<Item = ThreadEvent> {
        tools.restore_native(self.native.tools);
        for checkpoint in self.checkpoints {
            tools.recover(self.thread, checkpoint);
        }
        tools
            .settle(StopReason::Interrupted)
            .chain(
                self.native
                    .scopes
                    .into_iter()
                    .map(|id| ThreadEvent::NativeTimelineGap {
                        id,
                        reason: NativeTimelineGapReason::DriverDisconnected,
                    }),
            )
    }
}

/// Resolves unanswered requests and closes the open turn, in log order.
pub(crate) fn close_interrupted(entries: &[ThreadLogEntry]) -> Vec<ThreadEvent> {
    let Some(boundary) = entries.iter().rposition(|entry| {
        entry.event.opens_turn() || matches!(entry.event, ThreadEvent::TurnEnd { .. })
    }) else {
        return Vec::new();
    };
    if matches!(entries[boundary].event, ThreadEvent::TurnEnd { .. }) {
        return Vec::new();
    }
    let mut pending = Vec::new();
    let mut tools = OpenTools::default();
    for entry in &entries[boundary + 1..] {
        tools.observe(&entry.event);
        match &entry.event {
            ThreadEvent::PermissionRequest { id, .. } => {
                pending.push(interrupt_permission(id.clone()));
            }
            ThreadEvent::QuestionRequested { id, .. } => {
                pending.push(interrupt_question(id.clone()));
            }
            ThreadEvent::PermissionResolved { id, .. } => {
                pending.retain(|event| !matches!(event, ThreadEvent::PermissionResolved { id: waiting, .. } if id == waiting));
            }
            ThreadEvent::QuestionResolved { id, .. } => {
                pending.retain(|event| !matches!(event, ThreadEvent::QuestionResolved { id: waiting, .. } if id == waiting));
            }
            _ => {}
        }
    }
    pending.extend(tools.settle(StopReason::Interrupted));
    pending.push(interrupted_end());
    pending
}

pub(crate) fn interrupted_entries(
    permissions: Vec<PendingPermissionSummary>,
    questions: Vec<PendingQuestionSummary>,
    open: &[ThreadLogEntry],
    (background, work): (Vec<ToolCallId>, RestartWork<'_>),
    last: Option<Seq>,
    time_ms: u64,
) -> Vec<ThreadLogEntry> {
    let mut seq = last.map_or(Seq::FIRST, Seq::next);
    let mut pending: Vec<_> = permissions
        .into_iter()
        .map(|permission| (permission.seq, interrupt_permission(permission.id)))
        .chain(
            questions
                .into_iter()
                .map(|question| (question.seq, interrupt_question(question.id))),
        )
        .collect();
    pending.sort_unstable_by_key(|(seq, _)| seq.0);
    let mut tools = OpenTools::default();
    for id in background {
        tools.observe(&ThreadEvent::ToolCallUpdate(
            ToolCallUpdate::new(id).status(ToolStatus::Background),
        ));
    }
    for entry in open {
        tools.observe(&entry.event);
    }
    pending
        .into_iter()
        .map(|(_, event)| event)
        .chain(work.settle(tools))
        .chain([interrupted_end()])
        .map(|event| {
            let entry = ThreadLogEntry {
                event,
                seq,
                time_ms,
            };
            seq = seq.next();
            entry
        })
        .collect()
}

fn interrupt_permission(id: PermissionId) -> ThreadEvent {
    ThreadEvent::PermissionResolved {
        id,
        outcome: PermissionOutcome::Cancelled,
        by: PermissionResolver::Person,
    }
}

fn interrupt_question(id: QuestionId) -> ThreadEvent {
    ThreadEvent::QuestionResolved {
        id,
        outcome: QuestionOutcome::Interrupted,
    }
}

fn interrupted_end() -> ThreadEvent {
    ThreadEvent::TurnEnd {
        failure: None,
        stop_origin: None,
        reason: StopReason::Interrupted,
        detail: Some("The previous turn was interrupted before it could finish.".into()),
    }
}
