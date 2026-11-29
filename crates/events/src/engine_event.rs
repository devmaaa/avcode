use serde::{Deserialize, Serialize};

use crate::command::DriverSpec;
use crate::ids::{RequestId, Seq, ThreadId};
use crate::thread_event::ThreadEvent;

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
    /// Part of a thread log, sent in answer to [`crate::Command::ReplayThread`].
    ThreadReplay {
        thread: ThreadId,
        entries: Vec<ThreadLogEntry>,
    },
    /// A command could not be carried out. Nothing changed.
    CommandRejected {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread: Option<ThreadId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
        reason: String,
    },
    /// An event from a newer engine that this app does not know.
    #[serde(other)]
    Unknown,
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
