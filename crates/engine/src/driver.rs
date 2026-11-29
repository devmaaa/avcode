//! The seam every driver implements.
//!
//! A driver speaks one harness's protocol and turns it into thread events.
//! The engine opens one [`DriverSession`] per thread and asks it to run one
//! turn at a time; the session reports what happens through the [`Turn`] it is
//! handed, and returns when the turn is over.
//!
//! # How a real driver fits
//!
//! A real driver is two parts, kept apart so that the second can be tested
//! without a process (see `docs/architecture.md`, "Data flow"):
//!
//! - **The transport** starts the harness and moves lines: it writes the
//!   prompt, cancellation and permission answers to the harness's stdin and
//!   reads one protocol message per line from its stdout. It lives in the
//!   session and in [`DriverSession::run_turn`].
//! - **The translator** is a pure function from one protocol message, plus
//!   the state it keeps for the session, to thread events. It never touches
//!   the process, so it is tested by replaying recorded sessions. A message or
//!   field it does not know is logged and skipped; the turn stays alive.
//!
//! `run_turn` is then a loop: read a line, translate it, [`Turn::emit`] what
//! came out; when the harness asks for permission, call
//! [`Turn::request_permission`] and keep reading while the answer is pending;
//! when [`Turn::cancelled`] fires, send the harness its own interrupt and keep
//! reading until it confirms; return the stop reason the harness gave.
//!
//! A driver never writes [`ThreadEvent::UserMessage`],
//! [`ThreadEvent::PermissionRequest`], [`ThreadEvent::PermissionResolved`] or
//! [`ThreadEvent::TurnEnd`]; the thread task writes those, so every turn in a
//! thread log has the same frame whatever the driver does.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use avcode_events::{PermissionOption, PermissionOutcome, StopReason, ThreadEvent, ToolCallId};
use tokio::sync::{mpsc, oneshot, watch};

/// A boxed future, so that sessions of different drivers fit behind one trait
/// object.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// One thread's connection to its harness.
///
/// Owned by the thread's task, which is the only caller, so a session never
/// runs two turns at once.
pub trait DriverSession: Send + 'static {
    /// Runs one turn and returns why it stopped.
    ///
    /// The future may be dropped before it finishes: if the turn was cancelled
    /// and the session has not returned within the engine's grace period, the
    /// thread task drops it and ends the turn itself. A session must stay
    /// usable after that, or fail the next turn with a clear error.
    fn run_turn(&mut self, prompt: Prompt, turn: Turn) -> BoxFuture<'_, Result<StopReason, DriverError>>;
}

/// What the person sent to start a turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    pub text: String,
}

/// A driver failed. The turn ends with [`StopReason::Failed`] and this
/// message as its detail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriverError {
    message: String,
}

impl DriverError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for DriverError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DriverError {}

/// The thread task's side of one running turn, handed to the driver.
///
/// Everything a driver says during a turn goes through here, in order.
#[derive(Debug)]
pub struct Turn {
    output: mpsc::UnboundedSender<TurnOutput>,
    cancel: watch::Receiver<bool>,
}

/// What a driver sends to the thread task during a turn.
#[derive(Debug)]
pub(crate) enum TurnOutput {
    Event(ThreadEvent),
    Permission {
        tool_call: ToolCallId,
        options: Vec<PermissionOption>,
        reply: oneshot::Sender<PermissionOutcome>,
    },
}

impl Turn {
    pub(crate) fn new(
        output: mpsc::UnboundedSender<TurnOutput>,
        cancel: watch::Receiver<bool>,
    ) -> Self {
        Self { output, cancel }
    }

    /// Records a thread event. It is numbered, appended to the thread log and
    /// published in the order of the calls. Never blocks.
    pub fn emit(&self, event: ThreadEvent) {
        // The receiver lives as long as the turn; an error means the engine is
        // shutting down and nobody is left to tell.
        let _ = self.output.send(TurnOutput::Event(event));
    }

    /// Asks the person to allow or reject a tool call. The request is recorded
    /// at once; the returned future resolves with the answer. It resolves with
    /// [`PermissionOutcome::Cancelled`] if the turn is cancelled or ends first.
    ///
    /// The future does not borrow the turn, so a driver can keep reading its
    /// harness while the answer is pending.
    pub fn request_permission(
        &self,
        tool_call: ToolCallId,
        options: Vec<PermissionOption>,
    ) -> PermissionReply {
        let (reply, answer) = oneshot::channel();
        let _ = self.output.send(TurnOutput::Permission {
            tool_call,
            options,
            reply,
        });
        PermissionReply { answer }
    }

    /// Whether the person has asked to cancel this turn.
    pub fn is_cancelled(&self) -> bool {
        *self.cancel.borrow()
    }

    /// Resolves once the person asks to cancel this turn. A driver races its
    /// work against this and, when it fires, stops the harness and returns
    /// [`StopReason::Cancelled`].
    pub async fn cancelled(&self) {
        let mut cancel = self.cancel.clone();
        // An error means the thread task is gone, which also ends the turn.
        let _ = cancel.wait_for(|cancelled| *cancelled).await;
    }
}

/// The answer to a permission request, once the person gives it.
#[derive(Debug)]
pub struct PermissionReply {
    answer: oneshot::Receiver<PermissionOutcome>,
}

impl Future for PermissionReply {
    type Output = PermissionOutcome;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.answer)
            .poll(cx)
            .map(|answer| answer.unwrap_or(PermissionOutcome::Cancelled))
    }
}
