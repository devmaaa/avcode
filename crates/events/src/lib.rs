//! The data that crosses the boundary between avcode's app and its engine.
//!
//! The app sends a [`Command`]; the engine answers with [`EngineEvent`]s.
//! Inside an engine event, a [`ThreadEvent`] says one thing that happened in a
//! thread, wrapped in a [`ThreadLogEntry`] that carries its sequence number.
//! Everything here is plain serializable data: nothing in this crate could not
//! cross a socket (ADR 0007).
//!
//! # How these types evolve
//!
//! Thread logs are saved and read back by later versions of avcode, and the
//! engine may one day run in its own process, so a reader can meet data that
//! was written by an older or a newer writer. The rules that keep both working:
//!
//! - **Only add.** A new field gets `#[serde(default)]` (or is an `Option`),
//!   so an older log without it still reads. A field or variant that was ever
//!   written is never renamed or given a new meaning; it is retired by leaving
//!   it in place and no longer writing it.
//! - **Unknown is a value.** Every enum that is read back carries an `Unknown`
//!   variant marked `#[serde(other)]`, so an older avcode reading a newer log
//!   shows "something it does not know" instead of failing on the whole log.
//!   Unknown fields are ignored: no type here denies them.
//! - **Tags are explicit.** Variants are written as `snake_case` strings in a
//!   `type` field, never by position, so reordering a Rust enum changes nothing
//!   on disk.

mod catalogue;
mod command;
mod delegation;
mod discovery;
mod engine_event;
mod ids;
mod native_subagent;
mod permission_mode;
mod permission_request;
mod plan;
mod probe_failure;
mod question;
mod replay;
mod terminal_patch;
mod thread_event;
mod thread_summary;
mod tool_output_retention;
mod tool_payload;
mod turn_status;
mod wire_path;

/// Maximum encoded size of a decision evidence reply, including its envelope.
pub const MAX_DECISION_REPLY_BYTES: usize = 9 * 1024 * 1024;

pub use catalogue::{
    CatalogueInstallation, CatalogueKey, CatalogueModel, HarnessCatalogue, ModelChoice,
    ModelChoiceRefusal, ReasoningLevel,
};
pub use command::{Command, DriverSpec};
pub use delegation::{
    Delegate, DelegationAnswer, DelegationCall, DelegationCapabilities, DelegationError,
    DelegationErrorCode, DelegationId, DelegationLimits, DelegationLink, DelegationOutcome,
    DelegationOverview, DelegationRefusal, DelegationReply, DelegationRequest, DelegationResult,
    DelegationSelection, DelegationState, DelegationStatus, DelegationTarget, DelegationWake,
    EngineMessageSource, TurnId, WakeDeferral, WakeFailure, WakeId, WakeState,
};
pub use discovery::{
    DiscoveryFailure, DiscoveryResult, Harness, HarnessDiscovery, HarnessSet, Installation,
    LoginKind, LoginState, Readiness, VersionState,
};
pub use engine_event::{EngineEvent, RejectionKind, ThreadInfo, ThreadLogEntry};
pub use ids::{PermissionId, PermissionOptionId, RequestId, Seq, ThreadId, ToolCallId};
pub use native_subagent::{NativeSubagentItem, NativeTimelineGapReason};
pub use permission_mode::{PermissionMode, PermissionModeCause, PermissionResolver};
pub use permission_request::{
    PermissionDescription, PermissionIssue, PermissionOption, PermissionOptionKind,
    PermissionOutcome, PermissionTarget,
};
pub use plan::{PlanEntry, PlanEntryPriority, PlanEntryStatus};
pub use probe_failure::{ProbeFailure, ProbeIoKind};
pub use question::{
    Question, QuestionAnswer, QuestionDeclineReason, QuestionId, QuestionOption, QuestionOutcome,
    QuestionRequest, QuestionResponse,
};
pub use replay::{ReplayGap, ReplayPage, ThreadLogPage};
pub use terminal_patch::TerminalPatch;
pub use thread_event::{
    Diff, DiffOperation, Location, StopOrigin, SubagentStatus, ThreadEvent, ToolCall,
    ToolCallContent, ToolCallUpdate, ToolKind, ToolStatus,
};
pub use thread_summary::{
    PendingPermissionSummary, PendingQuestionSummary, ThreadActivity, ThreadSummary,
};
pub use tool_output_retention::ToolOutputRetention;
pub use tool_payload::ToolPayload;
pub use turn_status::{StopReason, TurnEnding, TurnFailure, Usage, UsageLimits, UsageWindow};

/// Maximum UTF-8 bytes in a prompt submitted from the composer.
pub const MAX_PROMPT_BYTES: usize = 256 * 1024;

/// Maximum length of a thread's title, in characters (Unicode scalar
/// values), whether the person renamed the thread or a delegation named it.
pub const MAX_THREAD_TITLE_CHARS: usize = 120;

/// Whether `title` is at most [`MAX_THREAD_TITLE_CHARS`] characters long.
pub fn title_fits(title: &str) -> bool {
    title.chars().nth(MAX_THREAD_TITLE_CHARS).is_none()
}

/// The most permission requests that wait for the person in one thread. A
/// request past it is refused at once ([`ThreadEvent::PermissionDeclinedAtLimit`]).
pub const MAX_WAITING_PERMISSIONS: usize = 64;
