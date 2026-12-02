//! The listing state derived from a thread log and the person's commands.

use avcode_events::{
    DelegationOverview, DelegationSelection, EngineMessageSource, Harness, ModelChoice,
    NativeSubagentItem, PendingPermissionSummary, Seq, StopOrigin, StopReason, ThreadActivity,
    ThreadEvent, ThreadLogEntry, ToolCallId, TurnEnding,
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
    /// The reasoning level the harness last reported in use.
    pub reasoning_level: Option<String>,
    /// The person's model choice, as last recorded in the log.
    pub model_choice: ModelChoice,
    /// How the last turn ended; cleared when a turn begins.
    pub last_turn_end: Option<TurnEnding>,
    /// A stop was requested for the running turn; cleared when it ends and
    /// when a turn begins.
    pub stop_requested: bool,
}

impl ThreadProjection {
    pub fn starting_tool<'a>(&self, event: &'a ThreadEvent) -> Option<&'a ToolCallId> {
        if !self.has_live_turn() {
            return None;
        }
        active_tools::starting_without_title(&self.active_tools, event)
    }

    pub fn background_tools(&self) -> impl Iterator<Item = &ToolCallId> {
        self.active_tools
            .iter()
            .filter(|tool| tool.background)
            .map(|tool| &tool.id)
    }

    pub fn tool_is_active(&self, id: &ToolCallId) -> bool {
        self.active_tools.iter().any(|tool| &tool.id == id)
    }

    pub fn has_live_turn(&self) -> bool {
        matches!(
            self.activity,
            ThreadActivity::Running
                | ThreadActivity::Stalled
                | ThreadActivity::WaitingForPermission
                | ThreadActivity::WaitingForQuestion
        )
    }

    fn begin(&mut self, entry: &ThreadLogEntry) {
        self.activity = ThreadActivity::Running;
        self.last_turn_end = None;
        self.stop_requested = false;
        self.turn_started_at_ms = Some(entry.time_ms);
        self.turn_started_seq = Some(entry.seq);
        self.pending_permissions.clear();
        self.active_tools.retain(|tool| tool.background);
        self.pending_questions
            .retain(|question| question.id.is_asynchronous());
    }

    fn end(
        &mut self,
        seq: Seq,
        reason: StopReason,
        (detail, origin): (Option<&str>, Option<StopOrigin>),
    ) {
        // Older logs wrote the engine's repair as a cancellation.
        let reason = if reason.is_interrupted(detail) {
            StopReason::Interrupted
        } else {
            reason
        };
        self.last_turn_end = Some(TurnEnding { reason, origin });
        self.stop_requested = false;
        self.activity = if reason == StopReason::Interrupted {
            ThreadActivity::Interrupted
        } else if reason == StopReason::Failed {
            ThreadActivity::Failed
        } else {
            ThreadActivity::Idle
        };
        self.turn_started_at_ms = None;
        self.turn_started_seq = None;
        self.active_tools.retain(|tool| tool.background);
        self.pending_permissions.clear();
        self.pending_questions
            .retain(|question| question.id.is_asynchronous());
        self.attention(seq);
    }

    /// Keeps a stop requested for the running turn. Only a running turn can
    /// be stopping, and a second request changes nothing.
    fn request_stop(&mut self) -> bool {
        let changed = self.has_live_turn() && !self.stop_requested;
        self.stop_requested |= changed;
        changed
    }

    fn permission_requested(&mut self, permission: PendingPermissionSummary) {
        let seq = permission.seq;
        self.pending_permissions
            .retain(|pending| pending.id != permission.id);
        self.pending_permissions.push(permission);
        self.update_waiting_activity();
        self.attention(seq);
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
            | ThreadEvent::EngineNotice { .. }
            | ThreadEvent::DelegationChanged { .. }
            | ThreadEvent::PermissionRequest { .. }
            | ThreadEvent::PermissionResolved { .. }
            | ThreadEvent::QuestionRequested { .. }
            | ThreadEvent::QuestionResolved { .. }
            | ThreadEvent::TurnEnd { .. }
            | ThreadEvent::TurnStopRequested
            | ThreadEvent::TurnProgress { .. }
            | ThreadEvent::PermissionModeChanged { .. }
            | ThreadEvent::ThreadModelReported { .. }
            | ThreadEvent::ReasoningLevelReported { .. }
            | ThreadEvent::ReasoningLevelCleared
            | ThreadEvent::ModelChoiceChanged { .. }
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
                project_assignment(record, selection, text);
            }
            record.projection.begin(entry);
        }
        ThreadEvent::EngineNotice { .. }
        | ThreadEvent::DelegationChanged {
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
            state.permission_requested(PendingPermissionSummary {
                id: id.clone(),
                tool_call: tool_call.clone(),
                options: options.clone(),
                title: tool_title.unwrap_or("Tool call").to_owned(),
                seq: entry.seq,
                subagent: subagent.clone(),
            });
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
        ThreadEvent::TurnProgress { stalled } => {
            let (from, to) = if *stalled {
                (ThreadActivity::Running, ThreadActivity::Stalled)
            } else {
                (ThreadActivity::Stalled, ThreadActivity::Running)
            };
            if state.activity != from {
                return false;
            }
            state.activity = to;
        }
        ThreadEvent::TurnStopRequested if state.request_stop() => {}
        ThreadEvent::TurnStopRequested => return false,
        ThreadEvent::TurnEnd {
            reason,
            detail,
            stop_origin,
            ..
        } => {
            state.end(entry.seq, *reason, (detail.as_deref(), *stop_origin));
        }
        ThreadEvent::PermissionModeChanged { effective, .. } => record.permission_mode = *effective,
        ThreadEvent::ThreadModelReported { .. }
        | ThreadEvent::ReasoningLevelReported { .. }
        | ThreadEvent::ReasoningLevelCleared
        | ThreadEvent::ModelChoiceChanged { .. } => {
            if !project_model(record, &entry.event) {
                return false;
            }
        }
        ThreadEvent::WorkingFolderRebound { working_directory } => {
            record.working_directory = Some(working_directory.clone());
            record.harness_session_id = None;
        }
        _ if !immediately_resolved && state.project_question(entry) => {}
        event => {
            let live_step = record.info.parent.is_some() && state.has_live_turn();
            let step_changed =
                active_tools::advance(&mut state.active_tools, event, tool_title, live_step);
            if !update_tool_title(state, event) && !step_changed {
                return false;
            }
        }
    }
    touch_summary(record, entry.time_ms);
    true
}

/// A delegated thread lists under its assignment and the selected harness and
/// model, which is also its model choice.
fn project_assignment(record: &mut ThreadRecord, selection: &DelegationSelection, text: &str) {
    let state = &mut record.projection;
    state.delegated_harness = Some(selection.harness);
    record.model = Some(selection.model.clone());
    state.model_choice = ModelChoice {
        model: record.model.clone(),
        reasoning_level: None,
    };
    if state.derived_title.is_none() {
        state.derived_title = Some(record.title.clone());
    }
    if record.title == UNTITLED {
        record.title = derive_title(text);
        state.derived_title = Some(record.title.clone());
    }
}

/// Applies a reported model or level, or the person's choice. Returns
/// whether the listing changed.
fn project_model(record: &mut ThreadRecord, event: &ThreadEvent) -> bool {
    let state = &mut record.projection;
    match event {
        ThreadEvent::ThreadModelReported { model } if record.model.as_ref() != Some(model) => {
            record.model = Some(model.clone());
        }
        ThreadEvent::ReasoningLevelReported { level }
            if state.reasoning_level.as_ref() != Some(level) =>
        {
            state.reasoning_level = Some(level.clone());
        }
        ThreadEvent::ReasoningLevelCleared => return state.reasoning_level.take().is_some(),
        ThreadEvent::ModelChoiceChanged { choice } if state.model_choice != *choice => {
            state.model_choice = choice.clone();
        }
        _ => return false,
    }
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
