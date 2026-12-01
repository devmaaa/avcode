//! Thread events: what happened in a thread, in avcode's own form.
//!
//! The shape follows session updates in the Agent Client Protocol schema
//! (`schema/v1/schema.json`), so an ACP harness needs almost no translation.
//! See `CONTEXT.md` for avcode's terminology.

use crate::{
    DelegationId, DelegationLink, DelegationRequest, DelegationState, DelegationWake,
    EngineMessageSource, NativeTimelineGapReason, QuestionDeclineReason, QuestionId,
    QuestionOutcome, QuestionRequest, Seq,
};

use serde::{Deserialize, Serialize};

use crate::ids::{PermissionId, PermissionOptionId, ToolCallId};
use crate::native_subagent::NativeSubagentItem;
use crate::permission_mode::{PermissionMode, PermissionModeCause, PermissionResolver};

/// One thing that happened in a thread.
///
/// Drivers produce most of these. A few are written only by the engine's
/// thread task, never by a driver: [`ThreadEvent::UserMessage`],
/// [`ThreadEvent::PermissionRequest`], [`ThreadEvent::PermissionResolved`],
/// [`ThreadEvent::PermissionModeChanged`], [`ThreadEvent::PermissionModeWaiting`]
/// and [`ThreadEvent::TurnEnd`]. That
/// keeps every turn in the log bracketed by exactly one user message and one
/// turn end, whatever the driver does.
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
    DelegationRequested(DelegationRequest),
    DelegatedThreadLinked(DelegationLink),
    DelegationChanged {
        delegation: DelegationId,
        state: DelegationState,
    },
    DelegationWakeChanged(DelegationWake),
    SubtreeStopRequested,
    /// A piece of the harness's answer, as markdown. Chunks split markup at
    /// arbitrary places; only their concatenation is meaningful.
    MessageChunk {
        text: String,
    },
    /// A piece of the harness's reasoning, as markdown.
    ThoughtChunk {
        text: String,
    },
    /// A new tool call.
    ToolCall(ToolCall),
    /// A change to a tool call announced earlier in the same thread.
    ToolCallUpdate(ToolCallUpdate),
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
    /// One item in a native subagent's timeline, saved in the owning thread.
    NativeSubagentEntry {
        id: String,
        item: NativeSubagentItem,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owning_turn_start: Option<Seq>,
    },
    /// Token and limit figures as the harness reports them.
    Usage(Usage),
    /// The harness reported the model in use for this thread.
    ThreadModelReported {
        model: String,
    },
    /// The turn stopped. The last event of every turn.
    TurnEnd {
        reason: StopReason,
        /// Human-readable detail, such as the error that failed the turn.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop_origin: Option<StopOrigin>,
    },
    /// The harness session was replaced, so the harness's history may differ.
    HarnessSessionReset,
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
}

impl ToolCall {
    pub fn new(id: ToolCallId, title: impl Into<String>, kind: ToolKind) -> Self {
        Self {
            id,
            title: title.into(),
            kind,
            status: ToolStatus::Pending,
            content: Vec::new(),
            locations: Vec::new(),
            raw_input: None,
            raw_output: None,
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
        if let Some(content) = &update.content {
            self.content.clone_from(content);
        }
        if let Some(locations) = &update.locations {
            self.locations.clone_from(locations);
        }
        if let Some(raw_input) = &update.raw_input {
            self.raw_input = Some(raw_input.clone());
        }
        if let Some(raw_output) = &update.raw_output {
            self.raw_output = Some(raw_output.clone());
        }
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Vec<ToolCallContent>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locations: Option<Vec<Location>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_output: Option<String>,
}

impl ToolCallUpdate {
    pub fn new(id: ToolCallId) -> Self {
        Self {
            id,
            title: None,
            kind: None,
            status: None,
            content: None,
            locations: None,
            raw_input: None,
            raw_output: None,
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
    Completed,
    Failed,
    #[serde(other)]
    Unknown,
}

impl ToolStatus {
    /// Whether the tool call has stopped and will not change status again.
    pub fn is_finished(self) -> bool {
        matches!(self, ToolStatus::Completed | ToolStatus::Failed)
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PermissionTarget {
    CommandLine {
        command: String,
    },
    Path {
        path: String,
    },
    Diff {
        tool_call: ToolCallId,
    },
    NetworkHost {
        host: String,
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

/// One choice offered by a permission request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionOption {
    pub id: PermissionOptionId,
    /// The label the harness gives the option.
    pub label: String,
    pub kind: PermissionOptionKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionOptionKind {
    AllowOnce,
    AllowAlways,
    RejectOnce,
    RejectAlways,
    #[serde(other)]
    Unknown,
}

/// The answer to a permission request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum PermissionOutcome {
    /// The person chose one of the offered options.
    Selected { option: PermissionOptionId },
    /// No choice was made: the turn was cancelled or ended first. A driver
    /// treats this as a rejection.
    Cancelled,
    /// An outcome written by a newer avcode; read as [`PermissionOutcome::Cancelled`].
    #[serde(other)]
    Unknown,
}

/// One step of a plan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanEntry {
    pub content: String,
    #[serde(default)]
    pub priority: PlanEntryPriority,
    #[serde(default)]
    pub status: PlanEntryStatus,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanEntryPriority {
    High,
    #[default]
    Medium,
    Low,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanEntryStatus {
    #[default]
    Pending,
    InProgress,
    Completed,
    #[serde(other)]
    Unknown,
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

/// Token and limit figures. Each harness reports a different subset, so every
/// figure is optional.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    /// Total tokens reported by the harness, which can include other categories.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
    /// Tokens currently in the context window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_used: Option<u64>,
    /// Size of the context window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_size: Option<u64>,
}

/// Why a turn stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    /// The harness finished its answer and waits for the person.
    Completed,
    MaxTokens,
    MaxTurnRequests,
    /// The harness refused to continue.
    Refusal,
    /// The person cancelled the turn.
    Cancelled,
    /// The driver or the harness failed; the turn's detail says how.
    Failed,
    /// The engine closed a turn left unfinished by a crash or quit.
    Interrupted,
    #[serde(other)]
    Unknown,
}

impl StopReason {
    /// Older logs represented the engine's repair as a cancellation with this detail.
    pub fn is_interrupted(self, detail: Option<&str>) -> bool {
        self == Self::Interrupted
            || (self == Self::Cancelled
                && detail == Some("The previous turn was interrupted before it could finish."))
    }
}
