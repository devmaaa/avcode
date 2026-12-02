//! The app's copy of one thread, built only by applying thread log entries.
//!
//! Nothing else changes it: the app sends commands and shows what comes back,
//! so what is on screen is always a replay of thread events. This module knows
//! nothing of GPUI and is tested on its own.

use std::collections::{BTreeSet, HashMap};

use avcode_events::{
    PermissionId, PermissionMode, PermissionOption, PermissionOutcome, PlanEntry, Seq, StopReason,
    SubagentStatus, ThreadEvent, ThreadId, ThreadLogEntry, ToolCall, ToolCallId, ToolCallUpdate,
    Usage,
};

use crate::permission::AutomaticPermission;
use crate::permission_mode::ModeChange;

pub(crate) mod activity;
pub(crate) mod answer;
pub(crate) mod delegation;
pub(crate) mod model_choice;
pub(crate) mod native;
mod permissions;
pub(crate) mod questions;
pub(crate) mod replay;
pub(crate) mod retry;
mod text_items;
pub(crate) mod tool_review;
mod tools;
pub(crate) mod turn_metadata;

/// One thing shown in the conversation, in order.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Item {
    User {
        text: String,
    },
    Engine {
        text: String,
        source: avcode_events::EngineMessageSource,
    },
    Delegation(avcode_events::DelegationId),
    /// A segment of the harness's answer. Work can appear between segments.
    Message {
        text: String,
    },
    Thought {
        text: String,
    },
    WithdrawnMessage {
        text: String,
    },
    Tool(ToolCall),
    Permission {
        id: PermissionId,
        tool_call: Option<usize>,
        options: Vec<PermissionOption>,
        outcome: Option<PermissionOutcome>,
        grant: Option<String>,
        target: Option<avcode_events::PermissionTarget>,
        automatic: Option<AutomaticPermission>,
        subagent: Option<String>,
    },
    Question {
        id: avcode_events::QuestionId,
        request: avcode_events::QuestionRequest,
        outcome: Option<avcode_events::QuestionOutcome>,
    },
    PermissionMode(ModeChange),
    Plan(Vec<PlanEntry>),
    Subagent {
        id: String,
        title: String,
        status: SubagentStatus,
    },
    HarnessSessionReset,
    ToolServerUnavailable,
    ToolServerPermissionAllowed(String),
    /// How many permission requests of this turn were refused at once
    /// because [`avcode_events::MAX_WAITING_PERMISSIONS`] were waiting.
    PermissionsDeclined(usize),
    QuestionNotice(String),
    EngineNotice(String),
    WorkingFolderRebound(String),
    HistoryNotice(replay::HistoryNotice),
    TurnEnd {
        reason: StopReason,
        /// The cause of a failure, when the engine identified it.
        failure: Option<avcode_events::TurnFailure>,
        detail: Option<String>,
        stop_origin: Option<avcode_events::StopOrigin>,
    },
}

/// What applying one log entry did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Applied {
    /// The item at this index was added or changed.
    Changed(usize),
    /// The thread changed, but no item did (usage, for instance).
    Other,
    /// Already applied, or nothing to show; the entry was skipped.
    Skipped,
    /// The entry is not the next one: events were missed. Nothing was applied;
    /// the caller asks the engine to replay the log after `after`.
    Gap { after: Option<Seq> },
}

#[derive(Debug)]
pub(crate) struct Thread {
    id: ThreadId,
    last_seq: Option<Seq>,
    permission_gap: Option<Seq>,
    items: Vec<Item>,
    /// Opening sequence and zero-based slot among this entry's new rows.
    item_openings: Vec<(Seq, usize)>,
    model: Option<String>,
    models: model_choice::ModelState,
    has_saved_mode: bool,
    pub(crate) timeline: activity::Timeline,
    pub(crate) answers: answer::Answers,
    message_items: text_items::TextItems,
    thought_items: text_items::TextItems,
    changed_text: Vec<usize>,
    /// The first answer row a correction changed, reflowed when the changed
    /// rows are taken.
    reflow_from: Option<usize>,
    /// How many times each row's text was replaced rather than extended.
    revisions: HashMap<usize, usize>,
    pending: BTreeSet<usize>,
    decisions: std::cell::OnceCell<questions::Decisions>,
    tool_calls: HashMap<ToolCallId, usize>,
    early_updates: HashMap<ToolCallId, ToolCallUpdate>,
    permissions: HashMap<PermissionId, usize>,
    questions: questions::Questions,
    permissions_by_tool: HashMap<ToolCallId, Vec<usize>>,
    pub(crate) delegations: delegation::Delegations,
    wake_items: HashMap<avcode_events::WakeId, usize>,
    pub(crate) native: native::NativeTimelines,
    plan: Option<usize>,
    turn_start: Option<usize>,
    turns: turn_metadata::Turns,
    usage: Option<Usage>,
    /// The open turn has had no word from the harness for a while.
    stalled: bool,
    /// A stop was requested for the open turn.
    stop_requested: bool,
    /// This turn's line counting requests declined at the waiting limit.
    declined: Option<usize>,
    /// The account's usage windows as last reported in this thread's log.
    usage_limits: Option<avcode_events::UsageLimits>,
    mode: ModeChange,
    waiting_mode: Option<PermissionMode>,
}

impl Thread {
    pub(crate) fn new(id: ThreadId) -> Self {
        Self {
            id,
            last_seq: None,
            permission_gap: None,
            items: Vec::new(),
            item_openings: Vec::new(),
            model: None,
            models: model_choice::ModelState::default(),
            has_saved_mode: false,
            timeline: activity::Timeline::default(),
            answers: answer::Answers::default(),
            message_items: text_items::TextItems::default(),
            thought_items: text_items::TextItems::default(),
            changed_text: Vec::new(),
            reflow_from: None,
            revisions: HashMap::new(),
            pending: BTreeSet::new(),
            decisions: Default::default(),
            tool_calls: HashMap::new(),
            early_updates: HashMap::new(),
            permissions: HashMap::new(),
            questions: questions::Questions::default(),
            permissions_by_tool: HashMap::new(),
            native: native::NativeTimelines::default(),
            delegations: delegation::Delegations::default(),
            wake_items: HashMap::new(),
            plan: None,
            turn_start: None,
            turns: turn_metadata::Turns::default(),
            usage: None,
            stalled: false,
            stop_requested: false,
            declined: None,
            usage_limits: None,
            mode: ModeChange::default(),
            waiting_mode: None,
        }
    }

    pub(crate) fn id(&self) -> &ThreadId {
        &self.id
    }

    pub(crate) fn items(&self) -> &[Item] {
        &self.items
    }

    pub(crate) fn turn_running(&self) -> bool {
        self.turn_start.is_some()
    }

    /// The usage windows last reported in this thread, saved or live; the
    /// reader judges by their reset times whether they still hold.
    pub(crate) fn usage_limits(&self) -> Option<&avcode_events::UsageLimits> {
        self.usage_limits.as_ref()
    }

    /// Whether the open turn has had no word from the harness for a while.
    pub(crate) fn stalled(&self) -> bool {
        self.stalled && self.turn_running()
    }

    /// Whether a stop was requested for the open turn, by anyone.
    pub(crate) fn stop_requested(&self) -> bool {
        self.stop_requested && self.turn_running()
    }

    pub(crate) fn in_running_turn(&self, index: usize) -> bool {
        self.turn_start.is_some_and(|start| index >= start)
    }

    pub(crate) fn permission_position(&self, id: &PermissionId) -> Option<(usize, Option<usize>)> {
        let &index = self.permissions.get(id)?;
        match self.items.get(index)? {
            Item::Permission { tool_call, .. } => Some((index, *tool_call)),
            _ => None,
        }
    }

    #[cfg(any(test, feature = "snapshots"))]
    pub(crate) fn pending_count(&self) -> usize {
        self.pending.len()
    }

    pub(crate) fn pending(&self) -> impl DoubleEndedIterator<Item = usize> + '_ {
        self.pending.iter().copied()
    }

    pub(crate) fn active_step(&self) -> Option<&str> {
        self.timeline
            .current()
            .and_then(|index| match &self.items[index] {
                Item::Tool(call) => Some(call.title.as_str()),
                _ => None,
            })
            .or_else(|| match self.items.get(self.plan?) {
                Some(Item::Plan(steps)) => activity::plan_step(steps),
                _ => None,
            })
    }

    pub(crate) fn last_seq(&self) -> Option<Seq> {
        self.last_seq
    }

    pub(crate) fn usage(&self) -> Option<&Usage> {
        self.usage.as_ref()
    }

    pub(crate) fn model(&self) -> Option<&str> {
        self.model.as_deref().filter(|model| !model.is_empty())
    }

    /// The model choice, the reported level and the latest refusal.
    pub(crate) fn models(&self) -> &model_choice::ModelState {
        &self.models
    }

    pub(crate) fn has_saved_mode(&self) -> bool {
        self.has_saved_mode
    }

    pub(crate) fn mode(&self) -> ModeChange {
        self.mode
    }

    pub(crate) fn waiting_mode(&self) -> Option<PermissionMode> {
        self.waiting_mode
    }

    /// Apply only the evidence entries selected by the engine for one request.
    pub(crate) fn permission_evidence(id: ThreadId, entries: &[ThreadLogEntry]) -> Self {
        let mut copy = Self::new(id);
        for entry in entries {
            copy.last_seq = (entry.seq > Seq::FIRST).then(|| Seq(entry.seq.0 - 1));
            copy.apply(entry);
        }
        copy
    }

    /// Applies the next log entry. Entries already applied are skipped, so a
    /// replay that overlaps live events is harmless.
    pub(crate) fn apply(&mut self, entry: &ThreadLogEntry) -> Applied {
        let expected = self.last_seq.map_or(Seq::FIRST, Seq::next);
        if entry.seq < expected {
            return Applied::Skipped;
        }
        if entry.seq > expected {
            return Applied::Gap {
                after: self.last_seq,
            };
        }
        self.last_seq = Some(entry.seq);
        if matches!(
            entry.event,
            ThreadEvent::Unknown
                | ThreadEvent::LogEntryUnreadable
                | ThreadEvent::LogEntryTooLarge { .. }
                | ThreadEvent::HarnessSessionReset
        ) || matches!(&entry.event,
            ThreadEvent::NativeSubagentEntry { id, item: avcode_events::NativeSubagentItem::Unknown, .. }
                | ThreadEvent::NativeTimelineGap { id, .. } if id.is_empty()
        ) {
            self.permission_gap = Some(entry.seq);
        }
        let changed = self.apply_timed(&entry.event, entry.time_ms);
        self.note_openings(entry.seq);
        self.update_native_placement(&entry.event);
        changed
    }

    fn note_openings(&mut self, seq: Seq) {
        let count = self.items.len() - self.item_openings.len();
        if count > 0 {
            let first = self
                .item_openings
                .last()
                .filter(|(opening, _)| *opening == seq)
                .map_or(0, |&(_, slot)| slot + 1);
            self.item_openings
                .extend((first..first + count).map(|slot| (seq, slot)));
        }
    }

    fn apply_timed(&mut self, event: &ThreadEvent, time: u64) -> Applied {
        if event.opens_turn() {
            self.turns.open(Some(time));
            if matches!(event, ThreadEvent::UserMessage { .. }) {
                self.timeline.start(self.items.len(), time);
            } else {
                self.timeline.start_engine(time);
            }
            self.answers.reset_at(self.items.len());
            self.message_items = text_items::TextItems::new_scope();
            self.thought_items = text_items::TextItems::new_scope();
            self.models.turn_opened();
        }
        if matches!(event, ThreadEvent::ModelChoiceChanged { .. }) {
            self.turns.forget_model_choice();
        }
        if self.models.apply(event).is_some() {
            return Applied::Other;
        }
        let applied = self
            .apply_text(event)
            .or_else(|| self.apply_native(event, time))
            .or_else(|| self.apply_question(event))
            .or_else(|| self.apply_delegation(event, time))
            .unwrap_or_else(|| self.apply_event(event));
        if let Applied::Changed(index) = applied {
            self.timeline.update(index, &self.items, &self.native);
        }
        if let ThreadEvent::TurnEnd { reason, detail, .. } = event {
            self.settle_turn(*reason, detail.as_deref(), time);
        }
        applied
    }

    pub(crate) fn settle_turn(&mut self, reason: StopReason, detail: Option<&str>, time: u64) {
        self.turns.close(time);
        self.turn_start = None;
        self.settle_native_permissions();
        self.settle_permissions();
        self.end_native_turn(reason, detail, time);
        self.timeline.settle(time, &self.items, &self.native);
        self.early_updates.clear();
        self.answers.reset_at(self.items.len());
        self.message_items = text_items::TextItems::new_scope();
        self.thought_items = text_items::TextItems::new_scope();
    }

    fn apply_event(&mut self, event: &ThreadEvent) -> Applied {
        if let Some(applied) = self.apply_permission(event) {
            return applied;
        }
        match event {
            ThreadEvent::UserMessage { text } => self.open_turn(Item::User { text: text.clone() }),
            ThreadEvent::ToolCall(call) => self.announce_tool(call),
            ThreadEvent::ToolCallUpdate(update) => self.update_tool(update),
            ThreadEvent::ProposedPlanChunk { id, text } => self.append_proposed_plan(id, text),
            ThreadEvent::PermissionModeWaiting { requested } => self.wait_for_mode(*requested),
            ThreadEvent::PermissionModeChanged {
                requested,
                effective,
                cause,
            } => {
                self.has_saved_mode = true;
                self.apply_mode(ModeChange {
                    requested: *requested,
                    effective: *effective,
                    cause: *cause,
                })
            }
            ThreadEvent::Plan { entries } => self.apply_plan(entries),
            ThreadEvent::Usage(_)
            | ThreadEvent::UsageLimits(_)
            | ThreadEvent::TurnProgress { .. }
            | ThreadEvent::TurnStopRequested => self.apply_report(event),
            ThreadEvent::ThreadModelReported { model } => {
                self.model = Some(model.clone());
                self.turns
                    .report_model(Some(model))
                    .map_or(Applied::Other, Applied::Changed)
            }
            ThreadEvent::TurnModelRerouted { model } => self
                .turns
                .reroute(model)
                .map_or(Applied::Other, Applied::Changed),
            ThreadEvent::TurnContext {
                working_directory,
                model,
            } => self
                .turns
                .context(working_directory.as_deref(), model.as_deref())
                .map_or(Applied::Other, Applied::Changed),
            ThreadEvent::LogEntryUnreadable => {
                self.reset_at_history_notice();
                self.push(Item::HistoryNotice(replay::HistoryNotice::Unreadable))
            }
            ThreadEvent::LogEntryTooLarge { original_bytes } => {
                self.reset_at_history_notice();
                self.push(Item::HistoryNotice(replay::HistoryNotice::Oversized(
                    *original_bytes,
                )))
            }
            ThreadEvent::HarnessSessionReset => {
                self.turns.report_model(None);
                self.push(Item::HarnessSessionReset)
            }
            ThreadEvent::HarnessConversationCleared => self.push(Item::EngineNotice(
                "Claude Code cleared its conversation. Earlier messages are still in this thread."
                    .into(),
            )),
            ThreadEvent::EngineNotice { text } => self.push(Item::EngineNotice(text.clone())),
            ThreadEvent::ToolServerUnavailable => self.push(Item::ToolServerUnavailable),
            ThreadEvent::ToolServerPermissionAllowed { tool } => {
                self.push(Item::ToolServerPermissionAllowed(tool.clone()))
            }
            ThreadEvent::WorkingFolderRebound { working_directory } => {
                self.turns.rebind(working_directory);
                self.push(Item::WorkingFolderRebound(working_directory.clone()))
            }
            ThreadEvent::TurnEnd {
                reason,
                failure,
                detail,
                stop_origin,
            } => {
                self.turn_start = None;
                self.stalled = false;
                self.stop_requested = false;
                // A quiet completed end adds no row, unless the turn said
                // nothing at all after the person's message.
                if *reason == StopReason::Completed
                    && detail.is_none()
                    && !matches!(self.items.last(), Some(Item::User { .. }))
                {
                    return Applied::Other;
                }
                self.push(Item::TurnEnd {
                    reason: *reason,
                    failure: *failure,
                    detail: detail.clone(),
                    stop_origin: *stop_origin,
                })
            }
            _ => Applied::Skipped,
        }
    }

    fn apply_plan(&mut self, entries: &[PlanEntry]) -> Applied {
        if let Some(index) = self.plan {
            self.items[index] = Item::Plan(entries.to_vec());
            Applied::Changed(index)
        } else {
            self.plan = Some(self.items.len());
            self.push(Item::Plan(entries.to_vec()))
        }
    }

    /// Reports that change no row: usage, usage limits, a quiet turn.
    fn apply_report(&mut self, event: &ThreadEvent) -> Applied {
        match event {
            ThreadEvent::Usage(usage) => self.usage = Some(usage.clone()),
            ThreadEvent::UsageLimits(limits) => self.usage_limits = Some(limits.clone()),
            ThreadEvent::TurnProgress { stalled } => {
                self.stalled = *stalled && self.turn_running();
            }
            ThreadEvent::TurnStopRequested => self.stop_requested = self.turn_running(),
            _ => {}
        }
        Applied::Other
    }

    pub(crate) fn reply_metadata(&self, item: usize) -> Option<&turn_metadata::ReplyMetadata> {
        self.turns.get(item)
    }

    pub(crate) fn first_reply_of_active_turn(&self) -> Option<usize> {
        self.turns.first_reply()
    }

    fn open_turn(&mut self, item: Item) -> Applied {
        if let Item::Engine {
            source: avcode_events::EngineMessageSource::DelegationResults { wake, .. },
            ..
        } = &item
        {
            self.wake_items.insert(wake.clone(), self.items.len());
        }
        self.turn_start = Some(self.items.len());
        self.plan = None;
        self.usage = None;
        self.stalled = false;
        self.stop_requested = false;
        self.declined = None;
        self.push(item)
    }

    fn push(&mut self, item: Item) -> Applied {
        self.items.push(item);
        Applied::Changed(self.items.len() - 1)
    }
}

#[cfg(test)]
mod oracle_tests;
#[cfg(test)]
mod order_tests;
#[cfg(test)]
mod permission_tests;
#[cfg(test)]
mod projection_tests;
#[cfg(test)]
mod retained_output_tests;
#[cfg(test)]
mod saved_pages;
#[cfg(test)]
mod tests;
