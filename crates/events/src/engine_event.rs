use serde::{Deserialize, Serialize};

use crate::catalogue::HarnessCatalogue;
use crate::command::DriverSpec;
use crate::discovery::DiscoveryResult;
use crate::ids::{RequestId, Seq, ThreadId};
use crate::replay::ThreadLogPage;
use crate::thread_event::{ThreadEvent, ToolCallContent};
use crate::thread_summary::ThreadSummary;

/// Anything the engine tells the app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EngineEvent {
    /// A thread was added to the thread tree.
    ThreadStarted {
        /// The request id of the [`crate::Command::StartThread`] that asked
        /// for it, when there was one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
        thread: ThreadInfo,
    },
    /// A live thread event, just appended to the thread's log.
    Thread {
        thread: ThreadId,
        entry: ThreadLogEntry,
    },
    /// The app fell behind. List threads and harness catalogues again and
    /// replay open logs from their last applied sequence. Durable entries
    /// may overlap live events after this notice.
    ThreadStreamLagged,
    /// Part of a thread log, sent in answer to [`crate::Command::ReplayThread`].
    ThreadReplay {
        thread: ThreadId,
        entries: Vec<ThreadLogEntry>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
    /// The newest bounded page in the requested range, in sequence order.
    ThreadReplayPage {
        thread: ThreadId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
        page: ThreadLogPage,
    },
    /// The saved entries behind a waiting permission and the version they establish.
    PermissionReview {
        thread: ThreadId,
        id: crate::PermissionId,
        seq: Seq,
        /// The first event in the scope that can supply tool evidence.
        scope_start: Seq,
        request: RequestId,
        version: Option<Seq>,
        other_waiting: usize,
        entries: Vec<ThreadLogEntry>,
    },
    /// A requested tool entry's content, when it was retained and is readable.
    ToolContent {
        thread: ThreadId,
        seq: Seq,
        request: RequestId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content: Option<Vec<ToolCallContent>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        raw_input: Option<String>,
    },
    /// The thread tree as records with parent ids, newest activity first.
    ThreadList {
        request: RequestId,
        threads: Vec<ThreadSummary>,
    },
    /// The latest listing information for a new or changed thread.
    ThreadSummaryChanged { summary: ThreadSummary },
    /// A thread and its log were deleted. One event is sent for each deletion.
    ThreadDeleted { thread: ThreadId },
    /// The complete discovery result, at startup or after a refresh.
    DiscoveryFinished { result: DiscoveryResult },
    /// A turn stopped because the engine could not save its progress.
    /// The thread log contains only the entries already saved.
    ThreadSaveFailed { thread: ThreadId, reason: String },
    /// Current threads with visible preparation notices.
    ThreadPreparation { threads: Vec<ThreadId> },
    /// The person's prompt is durable at this sequence number.
    PromptAccepted {
        thread: ThreadId,
        request: RequestId,
        seq: Seq,
    },
    /// The thread's model choice is durable, including a choice already saved.
    ModelChoiceAccepted {
        thread: ThreadId,
        request: RequestId,
    },
    /// A command whose outcome is recorded in the thread or summary finished.
    CommandCompleted { request: RequestId },
    /// An engine that was busy can accept more commands.
    CommandCapacityAvailable,
    /// The engine signalled a stop. A saved turn still awaits its turn end.
    TurnStopAccepted {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread: Option<ThreadId>,
        request: RequestId,
    },
    /// A command could not be carried out. Nothing changed.
    CommandRejected {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread: Option<ThreadId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
        /// Why, for the app to choose its own words and its reaction.
        #[serde(default)]
        kind: RejectionKind,
        /// Detail for logs and for a kind the app has no words for. Never
        /// shown to the person as it is when the kind is known.
        reason: String,
    },
    SubtreeStopAccepted {
        root: ThreadId,
        affected: Vec<ThreadId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
    DelegationCancelled {
        parent: ThreadId,
        delegation: crate::DelegationStatus,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
    /// Every harness catalogue the engine holds, in answer to
    /// [`crate::Command::ListHarnessCatalogues`]. A harness without an entry
    /// has reported nothing yet.
    HarnessCatalogues {
        request: RequestId,
        catalogues: Vec<HarnessCatalogue>,
    },
    /// A harness reported a new catalogue, or a saved one stopped applying,
    /// for example after the harness was updated. An empty catalogue means
    /// the harness default is all that is known.
    HarnessCatalogueChanged { catalogue: HarnessCatalogue },
    DelegationResultsDeliveryAccepted {
        parent: ThreadId,
        wake: crate::WakeId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
    /// An event from a newer engine that this app does not know.
    #[serde(other)]
    Unknown,
}

impl EngineEvent {
    pub fn request_id(&self) -> Option<RequestId> {
        match self {
            Self::ToolContent { request, .. }
            | Self::PermissionReview { request, .. }
            | Self::ThreadList { request, .. }
            | Self::PromptAccepted { request, .. }
            | Self::ModelChoiceAccepted { request, .. }
            | Self::TurnStopAccepted { request, .. }
            | Self::HarnessCatalogues { request, .. }
            | Self::CommandCompleted { request } => Some(*request),
            Self::ThreadStarted { request, .. }
            | Self::ThreadReplay { request, .. }
            | Self::ThreadReplayPage { request, .. }
            | Self::CommandRejected { request, .. }
            | Self::SubtreeStopAccepted { request, .. }
            | Self::DelegationCancelled { request, .. }
            | Self::DelegationResultsDeliveryAccepted { request, .. } => *request,
            _ => None,
        }
    }
}

/// Why a command was rejected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectionKind {
    /// The thread, or the parent named for a new thread, does not exist.
    ThreadNotFound,
    /// A turn is running in the thread, so a prompt cannot be sent.
    TurnRunning,
    /// No turn is running, so there is nothing to cancel.
    NoTurnRunning,
    /// Stop cancelled a queued message before it reached the thread task.
    PromptStopped,
    /// The driver has returned and its final output is being saved.
    TurnFinishing,
    /// The permission request is not waiting any more, or the option was not
    /// offered. A late click: nothing for the person to do.
    PermissionNotWaiting,
    /// The waiting request has newer material than the person reviewed.
    PermissionReviewChanged,
    /// The driver runs a harness and the command named no folder.
    WorkingFolderRequired,
    /// The folder is not an absolute path to an existing directory.
    WorkingFolderUnusable,
    /// The harness cannot be started now: not found, not signed in, or
    /// discovery is switched off or still running.
    HarnessNotReady,
    /// The driver can run neither the requested permission mode nor a
    /// narrower one.
    PermissionModeUnsupported,
    /// The engine could not read or save the thread.
    Storage,
    /// The requested read could not be buffered. It can be issued again.
    Busy,
    /// The named parent is archived.
    ThreadArchived,
    /// A turn is running in the thread or one of its descendants.
    SubtreeTurnRunning,
    /// A replay's persisted sequence skips one or more entries.
    ReplayGap,
    /// The question has already resolved or does not belong to this turn.
    QuestionNotWaiting,
    /// The answer did not match the questions and choices offered.
    InvalidQuestionAnswer,
    /// Discovery found a release older than the driver supports.
    HarnessUpdateNeeded,
    /// A model or reasoning level id that cannot be passed to a harness:
    /// too long or containing control characters.
    ModelChoiceInvalid,
    /// A new thread title is longer than [`crate::MAX_THREAD_TITLE_CHARS`].
    TitleTooLong,
    /// Anything else, including kinds written by a newer avcode.
    #[default]
    #[serde(other)]
    Other,
}

/// What the thread tree knows about one thread.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadInfo {
    pub id: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<ThreadId>,
    pub driver: DriverSpec,
}

/// One numbered entry of a thread log: a thread event as it was recorded.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadLogEntry {
    pub seq: Seq,
    /// When the engine recorded the event, in milliseconds since the Unix epoch.
    pub time_ms: u64,
    pub event: ThreadEvent,
}
