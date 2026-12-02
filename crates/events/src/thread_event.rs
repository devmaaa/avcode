//! Thread events: what happened in a thread, in avcode's own form.
//!
//! The shape follows session updates in the Agent Client Protocol schema
//! (`schema/v1/schema.json`), so an ACP harness needs almost no translation.
//! See `CONTEXT.md` for avcode's terminology.

use crate::{
    DelegationId, DelegationLink, DelegationRequest, DelegationState, DelegationWake,
    EngineMessageSource, ModelChoice, ModelChoiceRefusal, NativeTimelineGapReason, PlanEntry,
    QuestionDeclineReason, QuestionId, QuestionOutcome, QuestionRequest, Seq, StopReason,
    ToolPayload, TurnFailure, Usage, UsageLimits,
};

use serde::{Deserialize, Serialize};

use crate::ids::{PermissionId, ToolCallId};
use crate::native_subagent::NativeSubagentItem;
use crate::permission_mode::{PermissionMode, PermissionModeCause, PermissionResolver};
use crate::permission_request::{PermissionOption, PermissionOutcome, PermissionTarget};

/// One thing that happened in a thread.
///
/// Drivers produce most of these. The engine frames turns with
/// [`ThreadEvent::UserMessage`] or [`ThreadEvent::EngineMessage`],
/// [`ThreadEvent::TurnContext`] and exactly one [`ThreadEvent::TurnEnd`].
/// It also writes delegation ledger entries, the subtree stop entry,
/// permission mode changes and waiting choices, model choices, and the
/// requests and resolutions for permissions and questions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ThreadEvent {
    /// The person's message that starts a turn.
    UserMessage {
        text: String,
    },
    /// An engine-written assignment or delegation result that starts a turn.
    EngineMessage {
        text: String,
        source: EngineMessageSource,
    },
    /// The working folder and last verified model at the start of this turn.
    TurnContext {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        working_directory: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    },
    DelegationRequested(DelegationRequest),
    DelegatedThreadLinked(DelegationLink),
    DelegationChanged {
        delegation: DelegationId,
        state: DelegationState,
    },
    DelegationWakeChanged(DelegationWake),
    SubtreeStopRequested,
    /// A stop reached the running turn, whatever asked for it. The engine
    /// writes it once, when it signals the stop; the turn's end follows.
    TurnStopRequested,
    /// A piece of the harness's answer, as markdown. Chunks split markup at
    /// arbitrary places; only their concatenation is meaningful.
    MessageChunk {
        text: String,
    },
    /// Subsequent answer chunks belong to this harness item until another is announced.
    MessageItem {
        id: String,
    },
    /// Replace the text associated with an earlier answer item in this turn.
    MessageCorrected {
        id: String,
        text: String,
        #[serde(default, skip_serializing_if = "is_false")]
        continued: bool,
    },
    /// The harness withdrew these answer items before retrying the same turn.
    ModelRefusalRetried {
        retracted: Vec<String>,
        /// More items withdrawn by the same retry.
        #[serde(default, skip_serializing_if = "is_false")]
        continued: bool,
    },
    /// This answer item was replaced by a later harness message.
    AnswerRetracted {
        id: String,
    },
    /// A piece of the harness's reasoning, as markdown.
    ThoughtChunk {
        text: String,
    },
    /// Subsequent reasoning chunks belong to this harness item.
    ThoughtItem {
        id: String,
    },
    /// Replace reasoning already streamed for this item.
    ThoughtCorrected {
        id: String,
        text: String,
        #[serde(default, skip_serializing_if = "is_false")]
        continued: bool,
    },
    /// A new tool call. A repeated announcement replaces the current call
    /// with that id in the same timeline while preserving earlier log entries.
    ToolCall(ToolCall),
    /// A change to a tool call announced earlier in the same thread.
    ToolCallUpdate(ToolCallUpdate),
    /// A piece of the proposed plan belonging to an announced tool call.
    ProposedPlanChunk {
        id: ToolCallId,
        text: String,
    },
    /// The harness asks the person to allow or reject a tool call. Exactly one
    /// [`ThreadEvent::PermissionResolved`] with the same id follows, at the
    /// latest when the turn ends.
    PermissionRequest {
        id: PermissionId,
        tool_call: ToolCallId,
        options: Vec<PermissionOption>,
        /// What an "allow always" answer covers: the driver's name for this
        /// tool or command. The engine reads it back from the log to know
        /// what the person allowed for the rest of the thread. Absent when
        /// the request offers no such answer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        grant: Option<String>,
        /// The native subagent whose tool requires the decision.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subagent: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<PermissionTarget>,
    },
    /// The answer to a permission request.
    PermissionResolved {
        id: PermissionId,
        outcome: PermissionOutcome,
        /// Who answered. Written only when it was not the person.
        #[serde(default, skip_serializing_if = "PermissionResolver::is_person")]
        by: PermissionResolver,
    },
    /// A permission request the engine refused at once with the harness's
    /// refusing answer, because [`crate::MAX_WAITING_PERMISSIONS`] requests
    /// of the thread were already waiting. It never waited, so no
    /// [`ThreadEvent::PermissionRequest`] comes with it.
    PermissionDeclinedAtLimit {
        tool_call: ToolCallId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subagent: Option<String>,
    },
    /// The thread's permission mode was set, or a change of it was refused.
    /// The first entry of a thread log, and one more for every later change.
    /// `effective` is the mode in force from here on. It is narrower than
    /// `requested` when the harness cannot run the requested mode, or when
    /// the harness asked for more than the thread allows.
    PermissionModeChanged {
        requested: PermissionMode,
        effective: PermissionMode,
        cause: PermissionModeCause,
    },
    /// The person chose a wider permission mode while a turn was running.
    /// It waits for the next turn, which opens with a
    /// [`ThreadEvent::PermissionModeChanged`]. Any mode change in between
    /// replaces the waiting choice.
    PermissionModeWaiting {
        requested: PermissionMode,
    },
    /// The harness's list of steps. Each plan replaces the previous one.
    Plan {
        entries: Vec<PlanEntry>,
    },
    /// Start, progress or end of a native subagent.
    Subagent {
        /// The harness's id for the subagent, such as the tool call that
        /// started it.
        id: String,
        status: SubagentStatus,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// The immediate native subagent parent, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<String>,
        /// The spawning tool call in the parent's timeline.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool_call: Option<ToolCallId>,
    },
    /// Links a native timeline to the stable task in its harness session.
    NativeSubagentLinked {
        id: String,
        harness_session: String,
        task: String,
    },
    /// One item in a native subagent's timeline, saved in the owning thread.
    NativeSubagentEntry {
        id: String,
        item: NativeSubagentItem,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owning_turn_start: Option<Seq>,
    },
    /// Token and limit figures as the harness reports them.
    Usage(Usage),
    /// Account usage windows as reported by the harness.
    UsageLimits(UsageLimits),
    /// Whether the harness has gone quiet during an open turn.
    TurnProgress {
        stalled: bool,
    },
    /// The harness reported the model in use for this thread.
    ThreadModelReported {
        model: String,
    },
    /// A harness rerouted the open turn to another model.
    TurnModelRerouted {
        model: String,
    },
    /// The reasoning level the harness reported in use or accepted.
    ReasoningLevelReported {
        level: String,
    },
    /// The harness cleared the previous level without reporting a new one.
    ReasoningLevelCleared,
    /// The person's model choice, written by the engine; it applies from the next turn.
    ModelChoiceChanged {
        #[serde(default, flatten)]
        choice: ModelChoice,
    },
    /// The harness did not take a chosen value; the turn goes on with what it keeps.
    ModelChoiceRefused {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reasoning_level: Option<String>,
        #[serde(default)]
        reason: ModelChoiceRefusal,
    },
    /// The turn stopped. The last event of every turn.
    TurnEnd {
        reason: StopReason,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        failure: Option<TurnFailure>,
        /// Human-readable detail, such as the error that failed the turn.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop_origin: Option<StopOrigin>,
    },
    /// The harness session was replaced, so the harness's history may differ.
    HarnessSessionReset,
    /// The harness cleared the conversation within the same harness session.
    HarnessConversationCleared,
    /// A saved row could be read but its event could not be decoded.
    LogEntryUnreadable,
    /// A saved event exceeded the page's entry budget.
    LogEntryTooLarge {
        original_bytes: u64,
    },
    /// A question only the person can answer. The thread task assigns its id.
    QuestionRequested {
        #[serde(default)]
        id: QuestionId,
        #[serde(default, flatten)]
        question: QuestionRequest,
    },
    /// Exactly one follows each question request, at the latest when the turn ends.
    QuestionResolved {
        #[serde(default)]
        id: QuestionId,
        #[serde(default)]
        outcome: QuestionOutcome,
    },
    /// A question avcode declined before it could reach the person.
    QuestionDeclined {
        reason: QuestionDeclineReason,
        harness: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subagent: Option<String>,
    },
    /// Native subagents the live connection reports are still working
    /// after the parent prompt response.
    NativeWorkContinues {
        ids: Vec<String>,
    },
    NativeTimelineGap {
        id: String,
        reason: NativeTimelineGapReason,
    },
    WorkingFolderRebound {
        working_directory: String,
    },
    ToolServerUnavailable,
    ToolServerPermissionAllowed {
        tool: String,
    },
    /// An engine observation that needs attention in the thread.
    EngineNotice {
        text: String,
    },
    /// An event written by a newer avcode that this version does not know.
    #[serde(other)]
    Unknown,
}

impl ThreadEvent {
    pub fn opens_turn(&self) -> bool {
        matches!(self, Self::UserMessage { .. } | Self::EngineMessage { .. })
    }
}

/// A tool call as first announced.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: ToolCallId,
    pub title: String,
    #[serde(default)]
    pub kind: ToolKind,
    #[serde(default)]
    pub status: ToolStatus,
    /// The latest progress report while the tool is running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub content: Vec<ToolCallContent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locations: Vec<Location>,
    /// The input the harness gave the tool, as the JSON text it sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input: Option<String>,
    /// The output the tool gave back, as the JSON text the harness sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_output: Option<String>,
    #[serde(default, skip_serializing_if = "ToolPayload::is_empty")]
    pub payload: ToolPayload,
}

impl ToolCall {
    pub fn new(id: ToolCallId, title: impl Into<String>, kind: ToolKind) -> Self {
        Self {
            id,
            title: title.into(),
            kind,
            status: ToolStatus::Pending,
            progress: None,
            content: Vec::new(),
            locations: Vec::new(),
            raw_input: None,
            raw_output: None,
            payload: ToolPayload::default(),
        }
    }

    /// Applies an update to this tool call. Fields present in the update
    /// replace the current ones; absent fields are left as they are. A list
    /// in an update replaces the whole list, as in ACP.
    pub fn apply(&mut self, update: &ToolCallUpdate) {
        if let Some(title) = &update.title {
            self.title.clone_from(title);
        }
        if let Some(kind) = update.kind {
            self.kind = kind;
        }
        if let Some(status) = update.status {
            self.status = status;
        }
        if self.status.is_finished() {
            self.progress = None;
        } else if update.progress.is_some() {
            self.progress.clone_from(&update.progress);
        }
        crate::TerminalPatch::apply_content(self, update);
        if let Some(locations) = &update.locations {
            self.locations.clone_from(locations);
        }
        if update.raw_input.is_some() || update.payload.raw_input_bytes.is_some() {
            self.raw_input.clone_from(&update.raw_input);
            self.payload.raw_input_bytes = update.payload.raw_input_bytes;
            self.payload.raw_input_at = update.payload.raw_input_at;
        }
        if update.raw_output.is_some() || update.payload.raw_output_bytes.is_some() {
            self.raw_output.clone_from(&update.raw_output);
            self.payload.raw_output_bytes = update.payload.raw_output_bytes;
        }
        self.payload.edit_versions_omitted |= update.payload.edit_versions_omitted;
    }
}

/// A change to a tool call. Only the fields that changed are present.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolCallUpdate {
    pub id: ToolCallId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ToolKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ToolStatus>,
    /// The latest progress report while the tool is running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Vec<ToolCallContent>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locations: Option<Vec<Location>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_patch: Option<Box<crate::TerminalPatch>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_output: Option<String>,
    #[serde(default, skip_serializing_if = "ToolPayload::is_empty")]
    pub payload: ToolPayload,
    /// Internal driver output consumed by the recorder before publishing.
    #[serde(skip)]
    pub retention: Option<crate::ToolOutputRetention>,
}

impl ToolCallUpdate {
    pub fn new(id: ToolCallId) -> Self {
        Self {
            id,
            title: None,
            kind: None,
            status: None,
            progress: None,
            content: None,
            locations: None,
            terminal_patch: None,
            raw_input: None,
            raw_output: None,
            payload: ToolPayload::default(),
            retention: None,
        }
    }

    pub fn status(mut self, status: ToolStatus) -> Self {
        self.status = Some(status);
        self
    }

    pub fn content(mut self, content: Vec<ToolCallContent>) -> Self {
        self.content = Some(content);
        self
    }
}

/// What a tool call does, so the interface can choose how to show it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    Read,
    Edit,
    Delete,
    Move,
    Search,
    Execute,
    Think,
    Fetch,
    /// The harness asks to change how it works, such as leaving planning.
    SwitchMode,
    Delegate,
    /// Anything else, including kinds written by a newer avcode.
    #[default]
    #[serde(other)]
    Other,
}

/// Where a tool call is in its life.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    /// Not started: its input is still streaming, or it waits for permission.
    #[default]
    Pending,
    InProgress,
    /// The harness can continue this command after its turn ends.
    Background,
    Completed,
    Failed,
    Stopped,
    Declined,
    Unresolved,
    #[serde(other)]
    Unknown,
}

impl ToolStatus {
    /// Whether the tool call has stopped and will not change status again.
    pub fn is_finished(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Failed | Self::Stopped | Self::Declined | Self::Unresolved
        )
    }
}

/// What a tool call produced.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolCallContent {
    /// Text, as markdown.
    Text { text: String },
    /// A change to one file.
    Diff(Diff),
    /// Output of a command, as it appeared in the terminal.
    Terminal {
        output: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exit_code: Option<i64>,
    },
    /// Earlier terminal output was dropped from the retained tail.
    TerminalOmitted { omitted_bytes: u64 },
    /// The original payload exceeded the inline budget.
    Truncated {
        original_bytes: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        omitted_bytes: Option<u64>,
    },
    BinaryDiff {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        operation: Option<DiffOperation>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        old_size_bytes: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        new_size_bytes: Option<u64>,
    },
    #[serde(other)]
    Unknown,
}

/// A change to one file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Diff {
    pub path: String,
    /// The text before the change; absent for a new file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_text: Option<String>,
    pub new_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<DiffOperation>,
    /// A hunk as supplied by the harness, including its header and EOF markers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unified_patch: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DiffOperation {
    Modified,
    /// Before and after text whose position in the file was not verified.
    Replacement,
    Created,
    Deleted,
    Renamed {
        from_path: String,
    },
    Copied {
        from_path: String,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopOrigin {
    Person,
    SubtreeStop,
    CancelledDelegation,
    #[serde(other)]
    Unknown,
}

/// A file, and optionally a line in it, that a tool call reads or changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Location {
    pub path: String,
    /// One-based line number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubagentStatus {
    Started,
    Running,
    Completed,
    Failed,
    /// The harness reported that the native subagent's work was stopped.
    Cancelled,
    /// The harness reported no active work and gave no conclusive outcome.
    Idle,
    /// The harness reported that foreground work needs user action.
    RequiresAction,
    #[serde(other)]
    Unknown,
}

fn is_false(value: &bool) -> bool {
    !*value
}
