use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::ids::{PermissionId, RequestId, Seq, ThreadId};
use crate::permission_mode::PermissionMode;
use crate::permission_request::PermissionOutcome;
use crate::replay::ReplayPage;
use crate::{Harness, ModelChoice, QuestionAnswer, QuestionId};

/// A request from the app to the engine. The engine answers with engine
/// events; a command that cannot be carried out is answered with
/// [`crate::EngineEvent::CommandRejected`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    /// Start a thread on a driver. Answered with
    /// [`crate::EngineEvent::ThreadStarted`] carrying the same request id.
    StartThread {
        request: RequestId,
        driver: DriverSpec,
        /// The thread to start this one under, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<ThreadId>,
        /// The folder the harness works in, as an absolute path. Required by
        /// every driver that runs a harness; the scripted driver ignores it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        working_directory: Option<String>,
        /// The mode the person chose. A thread under a parent never runs
        /// wider than its parent.
        #[serde(default)]
        permission_mode: PermissionMode,
        /// The person's first message, saved together with the new thread.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        initial_prompt: Option<String>,
        /// The model and reasoning level to start on, written as the
        /// `model` and `reasoning_level` fields. Absent ones are left to the
        /// harness.
        #[serde(default, flatten)]
        choice: ModelChoice,
    },
    /// Replace a thread's model choice. Recorded at once with
    /// [`crate::ThreadEvent::ModelChoiceChanged`] and taking effect with the
    /// next turn. `None` in either field returns it to the harness default.
    SetModelChoice {
        thread: ThreadId,
        #[serde(default, flatten)]
        choice: ModelChoice,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
    /// Send every harness catalogue the engine holds, as one
    /// [`crate::EngineEvent::HarnessCatalogues`].
    ListHarnessCatalogues { request: RequestId },
    /// Change a thread's permission mode. Answered in the thread log with
    /// [`crate::ThreadEvent::PermissionModeChanged`]. A narrower mode takes
    /// effect at once, a wider one with the next turn.
    SetPermissionMode {
        thread: ThreadId,
        mode: PermissionMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
    /// Send the person's message, starting a turn. Rejected while a turn is
    /// running in that thread.
    SendPrompt {
        thread: ThreadId,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
    /// Stop the running turn. It ends with [`crate::StopReason::Cancelled`].
    CancelTurn {
        thread: ThreadId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
    /// Stop the initial prompt before the app knows its thread id.
    CancelStartThread {
        start: RequestId,
        request: RequestId,
    },
    /// Answer a permission request.
    AnswerPermission {
        thread: ThreadId,
        id: PermissionId,
        outcome: PermissionOutcome,
        /// Version of the permission evidence shown before allowing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reviewed_through: Option<Seq>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
    /// Send the thread log, from after `after` (or from the start), as one
    /// [`crate::EngineEvent::ThreadReplay`]. Live events keep arriving after
    /// it. A page instead answers with [`crate::EngineEvent::ThreadReplayPage`].
    ReplayThread {
        thread: ThreadId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<Seq>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        page: Option<ReplayPage>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
    /// Reads the evidence for an exact waiting permission request.
    ReadPermissionReview {
        thread: ThreadId,
        id: PermissionId,
        seq: Seq,
        request: RequestId,
    },
    /// Reads the full structured content saved for one tool log entry.
    ReadToolContent {
        thread: ThreadId,
        seq: Seq,
        request: RequestId,
    },
    /// List the thread tree, including threads that have no running task.
    /// Answered with [`crate::EngineEvent::ThreadList`].
    ListThreads {
        request: RequestId,
        #[serde(default, skip_serializing_if = "is_false")]
        include_archived: bool,
    },
    /// An empty title restores the title derived from the first message.
    RenameThread {
        thread: ThreadId,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
    SetThreadPinned {
        thread: ThreadId,
        pinned: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
    /// Applies to the thread and its descendants.
    SetThreadArchived {
        thread: ThreadId,
        archived: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
    /// Permanently deletes the thread, its descendants and their logs.
    DeleteThread {
        thread: ThreadId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
    /// Records the latest thread entry the person has seen.
    MarkThreadRead {
        thread: ThreadId,
        through: Seq,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
    MarkThreadUnread {
        thread: ThreadId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
    CancelDelegation {
        parent: ThreadId,
        delegation: crate::DelegationId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
    StopSubtree {
        root: ThreadId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
    DeliverDelegationResults {
        parent: ThreadId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
    /// Refresh the installations and login states of the known harnesses.
    /// Answered with [`crate::EngineEvent::DiscoveryFinished`]. Requests
    /// during a run share one follow-up check.
    DiscoverHarnesses,
    /// Update the installation pin and check discovery again.
    SetHarnessPin {
        harness: Harness,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            with = "crate::wire_path::optional"
        )]
        executable: Option<PathBuf>,
    },
    RebindWorkingFolder {
        thread: ThreadId,
        working_directory: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
    /// Answers or declines one pending question request.
    AnswerQuestion {
        #[serde(default = "default_thread")]
        thread: ThreadId,
        #[serde(default)]
        id: QuestionId,
        #[serde(default)]
        answer: QuestionAnswer,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
    /// A command from a newer avcode that this engine does not know.
    #[serde(other)]
    Unknown,
}

impl Command {
    /// The caller's correlation id, when it requested a receipt.
    pub fn request_id(&self) -> Option<RequestId> {
        match self {
            Self::StartThread { request, .. }
            | Self::ListHarnessCatalogues { request }
            | Self::CancelStartThread { request, .. }
            | Self::ReadPermissionReview { request, .. }
            | Self::ReadToolContent { request, .. }
            | Self::ListThreads { request, .. } => Some(*request),
            Self::SetModelChoice { request, .. }
            | Self::SetPermissionMode { request, .. }
            | Self::SendPrompt { request, .. }
            | Self::CancelTurn { request, .. }
            | Self::AnswerPermission { request, .. }
            | Self::ReplayThread { request, .. }
            | Self::RenameThread { request, .. }
            | Self::SetThreadPinned { request, .. }
            | Self::SetThreadArchived { request, .. }
            | Self::DeleteThread { request, .. }
            | Self::MarkThreadRead { request, .. }
            | Self::MarkThreadUnread { request, .. }
            | Self::CancelDelegation { request, .. }
            | Self::StopSubtree { request, .. }
            | Self::DeliverDelegationResults { request, .. }
            | Self::RebindWorkingFolder { request, .. }
            | Self::AnswerQuestion { request, .. } => *request,
            Self::DiscoverHarnesses | Self::SetHarnessPin { .. } | Self::Unknown => None,
        }
    }

    /// Supplies a correlation id to a command whose caller omitted it.
    #[doc(hidden)]
    pub fn supply_request_id(&mut self, id: RequestId) -> bool {
        let (Self::SetModelChoice { request, .. }
        | Self::SetPermissionMode { request, .. }
        | Self::SendPrompt { request, .. }
        | Self::CancelTurn { request, .. }
        | Self::AnswerPermission { request, .. }
        | Self::ReplayThread { request, .. }
        | Self::RenameThread { request, .. }
        | Self::SetThreadPinned { request, .. }
        | Self::SetThreadArchived { request, .. }
        | Self::DeleteThread { request, .. }
        | Self::MarkThreadRead { request, .. }
        | Self::MarkThreadUnread { request, .. }
        | Self::CancelDelegation { request, .. }
        | Self::StopSubtree { request, .. }
        | Self::DeliverDelegationResults { request, .. }
        | Self::RebindWorkingFolder { request, .. }
        | Self::AnswerQuestion { request, .. }) = self
        else {
            return false;
        };
        if request.is_some() {
            return false;
        }
        *request = Some(id);
        true
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn default_thread() -> ThreadId {
    ThreadId::new("")
}

/// Which driver a thread runs on, and what it needs to start.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "driver", rename_all = "snake_case")]
pub enum DriverSpec {
    /// The scripted driver, playing the script of this name.
    Scripted { script: String },
    /// Claude Code, using the explicit configuration or discovery.
    Claude,
    /// Codex, through `codex app-server`.
    Codex,
    /// Antigravity, through `agy acp`.
    Antigravity,
    /// A driver written by a newer avcode.
    #[serde(other)]
    Unknown,
}
