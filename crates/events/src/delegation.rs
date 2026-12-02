//! The delegation tool contract and the durable attribution of engine messages.

use serde::{Deserialize, Serialize};

use crate::{
    Harness, PendingPermissionSummary, PermissionMode, PermissionModeCause, Seq, ThreadId,
    ToolCallId,
};

/// A turn is identified by its opening entry's sequence within its thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TurnId(pub Seq);

impl Default for TurnId {
    fn default() -> Self {
        Self(Seq(0))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DelegationId(pub String);

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WakeId(pub String);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EngineMessageSource {
    DelegatedAssignment {
        parent: ThreadId,
        delegation: DelegationId,
        selection: DelegationSelection,
    },
    DelegationResults {
        wake: WakeId,
        delegations: Vec<DelegationId>,
    },
    AsyncQuestionAnswer,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delegate {
    #[serde(default)]
    pub client_request_id: String,
    #[serde(default)]
    pub task: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<Harness>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<PermissionMode>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DelegationCall {
    Capabilities,
    Delegate(Delegate),
    Status {
        delegation: DelegationId,
    },
    Cancel {
        delegation: DelegationId,
    },
    #[serde(other)]
    Unknown,
}

pub type DelegationReply = Result<DelegationAnswer, DelegationError>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DelegationAnswer {
    Capabilities(DelegationCapabilities),
    Delegated {
        #[serde(default)]
        delegation: DelegationStatus,
    },
    Status {
        #[serde(default)]
        delegation: DelegationStatus,
    },
    Cancelled {
        #[serde(default)]
        delegation: DelegationStatus,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DelegationSelection {
    pub harness: Harness,
    pub model: String,
}

impl Default for DelegationSelection {
    fn default() -> Self {
        Self {
            harness: unknown_harness(),
            model: String::new(),
        }
    }
}

fn unknown_harness() -> Harness {
    Harness::Unknown
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegationTarget {
    #[serde(default = "unknown_harness")]
    pub harness: Harness,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub default_model: String,
    #[serde(default)]
    pub permission_modes: Vec<PermissionMode>,
    #[serde(default)]
    pub remaining: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DelegationLimits {
    pub depth: u8,
    pub per_root: u8,
    pub app_wide: u8,
    pub per_harness: u8,
    pub per_cohort: u8,
    pub wakes_per_cohort: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegationCapabilities {
    #[serde(default)]
    pub targets: Vec<DelegationTarget>,
    pub defaults: Option<DelegationSelection>,
    #[serde(default)]
    pub permission_ceiling: PermissionMode,
    #[serde(default)]
    pub limits: DelegationLimits,
    #[serde(default)]
    pub remaining_root: u8,
    #[serde(default)]
    pub remaining_app: u8,
    #[serde(default)]
    pub remaining_cohort: u8,
    #[serde(default)]
    pub remaining_automatic_wakes: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DelegationErrorCode {
    InvalidArgument,
    NoActiveTurn,
    NotFound,
    RequestConflict,
    HarnessUnavailable,
    ModelUnsupported,
    PermissionCeiling,
    PersonRefused,
    LimitReached,
    StorageUnavailable,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DelegationError {
    pub code: DelegationErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<DelegationRefusal>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DelegationRefusal {
    Depth,
    PerRoot,
    AppWide,
    PerHarness,
    PerCohort,
    HarnessUnavailable,
    ModelUnsupported,
    PermissionCeiling,
    StorageUnavailable,
    Person,
    ReadOnly,
    /// The parent thread already had [`crate::MAX_WAITING_PERMISSIONS`]
    /// requests waiting, so the launch was never asked; it can be retried
    /// once one is answered.
    WaitingLimit,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DelegationRequest {
    pub id: DelegationId,
    pub turn: TurnId,
    pub cohort: TurnId,
    pub client_request_id: String,
    pub tool_call: ToolCallId,
    pub title: String,
    pub selection: DelegationSelection,
    pub requested_mode: PermissionMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignment: Option<Box<str>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_mode: Option<PermissionMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode_narrowing: Option<PermissionModeCause>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_directory: Option<String>,
}

impl Default for DelegationRequest {
    fn default() -> Self {
        Self {
            id: Default::default(),
            turn: Default::default(),
            cohort: Default::default(),
            client_request_id: String::new(),
            tool_call: ToolCallId(String::new()),
            title: String::new(),
            selection: Default::default(),
            requested_mode: Default::default(),
            assignment: None,
            effective_mode: None,
            mode_narrowing: None,
            working_directory: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegationLink {
    pub delegation: DelegationId,
    pub child: ThreadId,
    pub turn: TurnId,
    pub effective_mode: PermissionMode,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DelegationStatus {
    pub id: DelegationId,
    pub title: String,
    pub selection: DelegationSelection,
    pub effective_mode: PermissionMode,
    pub state: DelegationState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_permissions: Vec<PendingPermissionSummary>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DelegationState {
    AwaitingPermission,
    Running,
    Stopping,
    Settled {
        #[serde(default)]
        result: DelegationResult,
    },
    Rejected {
        #[serde(default)]
        error: DelegationError,
    },
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DelegationResult {
    pub outcome: DelegationOutcome,
    pub excerpt: String,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_end: Option<Seq>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DelegationOutcome {
    Completed,
    Failed,
    Cancelled,
    Interrupted,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DelegationWake {
    pub id: WakeId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<TurnId>,
    pub cohort: TurnId,
    pub delegations: Vec<DelegationId>,
    pub state: WakeState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deferral: Option<WakeDeferral>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<WakeFailure>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WakeState {
    Claimed,
    Delivered,
    Deferred,
    Dispatched,
    Unconfirmed,
    Failed,
    #[default]
    #[serde(other)]
    Unknown,
}

impl WakeState {
    pub fn in_flight(self) -> bool {
        matches!(self, Self::Claimed | Self::Dispatched)
    }

    pub fn held(self) -> bool {
        matches!(self, Self::Deferred | Self::Failed | Self::Unconfirmed)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WakeDeferral {
    Restart,
    Stop,
    HarnessUnavailable,
    AutomaticWakeLimit,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WakeFailure {
    DriverFailed,
    MissingAcknowledgement,
    PermissionMode,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DelegationOverview {
    pub unfinished: usize,
    pub results_waiting: usize,
    /// The next explicit wake may repeat results the harness already received.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub resend_may_repeat: bool,
}
