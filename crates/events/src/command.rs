use serde::{Deserialize, Serialize};

use crate::ids::{PermissionId, RequestId, Seq, ThreadId};
use crate::thread_event::PermissionOutcome;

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
    },
    /// Send the person's message, starting a turn. Rejected while a turn is
    /// running in that thread.
    SendPrompt { thread: ThreadId, text: String },
    /// Stop the running turn. It ends with [`crate::StopReason::Cancelled`].
    CancelTurn { thread: ThreadId },
    /// Answer a permission request.
    AnswerPermission {
        thread: ThreadId,
        id: PermissionId,
        outcome: PermissionOutcome,
    },
    /// Send the thread log, from after `after` (or from the start), as one
    /// [`crate::EngineEvent::ThreadReplay`]. Live events keep arriving after
    /// it, and the sequence numbers continue without a gap.
    ReplayThread {
        thread: ThreadId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<Seq>,
    },
    /// A command from a newer avcode that this engine does not know.
    #[serde(other)]
    Unknown,
}

/// Which driver a thread runs on, and what it needs to start.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "driver", rename_all = "snake_case")]
pub enum DriverSpec {
    /// The scripted driver, playing the script of this name.
    Scripted { script: String },
    /// A driver written by a newer avcode.
    #[serde(other)]
    Unknown,
}
