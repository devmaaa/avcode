//! The listing state derived from a thread log and the person's commands.

use avcode_events::{
    DelegationOverview, EngineMessageSource, Harness, NativeSubagentItem, PendingPermissionSummary,
    Seq, StopReason, ThreadActivity, ThreadEvent, ThreadLogEntry, ToolCallId,
};

use crate::{
    ThreadRecord,
    thread_title::{UNTITLED, derive_title},
};

mod active_tools;
#[cfg(test)]
mod tests;

pub(crate) use active_tools::ActiveTool;
mod questions;

/// The mutable listing fields stored next to a thread's record.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThreadProjection {
    pub activity: ThreadActivity,
    pub delegations: Option<DelegationOverview>,
    pub delegated_harness: Option<Harness>,
    pub pending_permissions: Vec<PendingPermissionSummary>,
    pub pending_questions: Vec<avcode_events::PendingQuestionSummary>,
    pub unread: bool,
    pub pinned: bool,
    pub archived: bool,
    pub title_is_manual: bool,
    pub turn_started_at_ms: Option<u64>,
    pub last_attention_seq: Option<Seq>,
    pub(crate) read_through: Option<Seq>,
    pub(crate) derived_title: Option<String>,
    pub(crate) updated_at_ms: Option<u64>,
    pub turn_started_seq: Option<Seq>,
    pub activity_order: u64,
    pub(crate) active_tools: Vec<ActiveTool>,
}

impl ThreadProjection {
    pub fn starting_tool<'a>(&self, event: &'a ThreadEvent) -> Option<&'a ToolCallId> {
        if !self.has_live_turn() {
            return None;
        }
        active_tools::starting_without_title(&self.active_tools, event)
    }

    pub fn has_live_turn(&self) -> bool {
        matches!(
            self.activity,
            ThreadActivity::Running
                | ThreadActivity::WaitingForPermission
                | ThreadActivity::WaitingForQuestion
        )
    }

    fn begin(&mut self, entry: &ThreadLogEntry) {
        self.activity = ThreadActivity::Running;
        self.turn_started_at_ms = Some(entry.time_ms);
        self.turn_started_seq = Some(entry.seq);
        self.pending_permissions.clear();
        self.active_tools.clear();
        self.pending_questions.clear();
    }

    fn attention(&mut self, seq: Seq) {
        self.last_attention_seq = Some(seq);
        self.unread |= Some(seq) > self.read_through;
    }
}

/// Whether an event can change the listing projection.
pub fn affects_summary(event: &ThreadEvent) -> bool {
    matches!(
        event,
        ThreadEvent::UserMessage { .. }
            | ThreadEvent::EngineMessage { .. }
            | ThreadEvent::DelegationChanged { .. }
            | ThreadEvent::PermissionRequest { .. }
            | ThreadEvent::PermissionResolved { .. }
            | ThreadEvent::QuestionRequested { .. }
            | ThreadEvent::QuestionResolved { .. }
            | ThreadEvent::TurnEnd { .. }
            | ThreadEvent::PermissionModeChanged { .. }
            | ThreadEvent::ThreadModelReported { .. }
            | ThreadEvent::WorkingFolderRebound { .. }
    ) || title_of_tool(event).is_some()
        || active_tools::changes_status(event)
}

pub(crate) type ToolInThread<'a> = (Option<&'a str>, &'a ToolCallId);

pub fn title_of_tool(event: &ThreadEvent) -> Option<(ToolInThread<'_>, &str)> {
    match event {
        ThreadEvent::ToolCall(call) => Some(((None, &call.id), &call.title)),
        ThreadEvent::ToolCallUpdate(update) => Some(((None, &update.id), update.title.as_deref()?)),
        ThreadEvent::NativeSubagentEntry {
            id,
            item: NativeSubagentItem::ToolCall(call),
            ..
        } => Some(((Some(id), &call.id), &call.title)),
        ThreadEvent::NativeSubagentEntry {
            id,
            item: NativeSubagentItem::ToolCallUpdate(update),
            ..
        } => Some(((Some(id), &update.id), update.title.as_deref()?)),
        _ => None,
    }
}

/// Advances a record by one entry. The tool title is looked up from earlier
/// entries only for a permission request. A request resolved in the same
/// batch by the engine never waited for the person.
pub fn project(
    record: &mut ThreadRecord,
    entry: &ThreadLogEntry,
    tool_title: Option<&str>,
    immediately_resolved: bool,
) -> bool {
    let state = &mut record.projection;
    match &entry.event {
        ThreadEvent::UserMessage { text } => {
            let title = state
                .derived_title
                .get_or_insert_with(|| derive_title(text));
            if !state.title_is_manual {
                record.title.clone_from(title);
            }
            state.begin(entry);
        }
        ThreadEvent::EngineMessage { text, source } => {
            if let EngineMessageSource::DelegatedAssignment { selection, .. } = source {
                state.delegated_harness = Some(selection.harness);
                record.model = Some(selection.model.clone());
                if state.derived_title.is_none() {
                    state.derived_title = Some(record.title.clone());
                }
                if record.title == UNTITLED {
                    record.title = derive_title(text);
                    state.derived_title = Some(record.title.clone());
                }
            }
            state.begin(entry);
        }
        ThreadEvent::DelegationChanged {
            state: avcode_events::DelegationState::Settled { .. },
            ..
        } => {
            state.attention(entry.seq);
        }
        ThreadEvent::PermissionRequest {
            id,
            tool_call,
            options,
            subagent,
            ..
        } if !immediately_resolved => {
            state
                .pending_permissions
                .retain(|pending| pending.id != *id);
            state.pending_permissions.push(PendingPermissionSummary {
                id: id.clone(),
                tool_call: tool_call.clone(),
                options: options.clone(),
                title: tool_title.unwrap_or("Tool call").to_owned(),
                seq: entry.seq,
                subagent: subagent.clone(),
            });
            state.activity = ThreadActivity::WaitingForPermission;
            state.attention(entry.seq);
        }
        ThreadEvent::PermissionResolved { id, .. } => {
            let previous = state.pending_permissions.len();
            state
                .pending_permissions
                .retain(|pending| pending.id != *id);
            if state.pending_permissions.len() == previous {
                return false;
            }
            state.update_waiting_activity();
        }
        ThreadEvent::TurnEnd { reason, detail, .. } => {
            state.activity = if reason.is_interrupted(detail.as_deref()) {
                ThreadActivity::Interrupted
            } else if *reason == StopReason::Failed {
                ThreadActivity::Failed
            } else {
                ThreadActivity::Idle
            };
            state.turn_started_at_ms = None;
            state.turn_started_seq = None;
            state.active_tools.clear();
            state.pending_permissions.clear();
            state.pending_questions.clear();
            state.attention(entry.seq);
        }
        ThreadEvent::PermissionModeChanged { effective, .. } => record.permission_mode = *effective,
        ThreadEvent::ThreadModelReported { model } if record.model.as_ref() != Some(model) => {
            record.model = Some(model.clone());
        }
        ThreadEvent::WorkingFolderRebound { working_directory } => {
            record.working_directory = Some(working_directory.clone());
            record.harness_session_id = None;
        }
        _ if !immediately_resolved && state.project_question(entry) => {}
        event => {
            let step_changed = record.info.parent.is_some()
                && state.has_live_turn()
                && active_tools::advance(&mut state.active_tools, event, tool_title);
            if !update_tool_title(state, event) && !step_changed {
                return false;
            }
        }
    }
    touch_summary(record, entry.time_ms);
    true
}

fn update_tool_title(state: &mut ThreadProjection, event: &ThreadEvent) -> bool {
    let Some(((subagent, id), title)) = title_of_tool(event) else {
        return false;
    };
    let mut changed = false;
    for pending in &mut state.pending_permissions {
        if pending.tool_call == *id
            && pending.subagent.as_deref() == subagent
            && pending.title != title
        {
            title.clone_into(&mut pending.title);
            changed = true;
        }
    }
    changed
}

pub(crate) fn touch_summary(record: &mut ThreadRecord, time_ms: u64) {
    let updated = record
        .projection
        .updated_at_ms
        .unwrap_or(record.created_at_ms);
    record.projection.updated_at_ms = Some(updated.max(time_ms));
}

/// Whether two adjacent events are a request the engine answered without waiting.
pub fn immediately_resolved(entry: &ThreadEvent, next: Option<&ThreadEvent>) -> bool {
    use avcode_events::{PermissionOutcome, PermissionResolver};
    matches!((entry, next), (
        ThreadEvent::PermissionRequest { id, .. },
        Some(ThreadEvent::PermissionResolved { id: resolved, by, outcome }),
    ) if id == resolved && (matches!(by, PermissionResolver::Mode | PermissionResolver::Grant)
        || *outcome == PermissionOutcome::Cancelled))
        || matches!((entry, next), (
            ThreadEvent::QuestionRequested { id, .. },
            Some(ThreadEvent::QuestionResolved { id: resolved, outcome: avcode_events::QuestionOutcome::TurnEnded }),
        ) if id == resolved)
}

#[derive(Clone, Debug)]
pub enum ThreadChange {
    Rename(String),
    Pin(bool),
    Archive(bool),
    Read(Seq),
    Unread,
}

impl ThreadChange {
    /// Applies a management command. History time is unchanged by reading, pinning and archiving.
    pub fn apply(&self, record: &mut ThreadRecord, last_seq: Option<Seq>, time_ms: u64) {
        let state = &mut record.projection;
        match self {
            Self::Rename(title) => {
                let title = title.trim();
                let manual = !title.is_empty();
                let title = if manual {
                    title
                } else {
                    state.derived_title.as_deref().unwrap_or(UNTITLED)
                };
                if record.title != title || state.title_is_manual != manual {
                    title.clone_into(&mut record.title);
                    state.title_is_manual = manual;
                    touch_summary(record, time_ms);
                }
            }
            Self::Pin(pinned) => state.pinned = *pinned,
            Self::Archive(archived) => state.archived = *archived,
            Self::Read(through) => {
                let through = last_seq.map(|last| last.min(*through));
                state.read_through = state.read_through.max(through);
                if through >= state.last_attention_seq {
                    state.unread = false;
                }
            }
            Self::Unread => {
                state.last_attention_seq = state.last_attention_seq.max(last_seq);
                state.unread = true;
            }
        }
    }
}
