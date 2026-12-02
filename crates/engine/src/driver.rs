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

pub(crate) mod progress;

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use avcode_events::{
    DelegationCall, DelegationErrorCode, DelegationReply, EngineMessageSource, ModelChoice,
    PermissionMode, PermissionOption, PermissionOutcome, QuestionOutcome, QuestionRequest,
    StopReason, ThreadEvent, ToolCallId, ToolKind, TurnFailure,
};
use tokio::sync::{mpsc, oneshot, watch};

use crate::delegation::channel::{Caller, Invocation};
use crate::delegation::policy::error;
use crate::question_form::QuestionForm;

/// A boxed future, so that sessions of different drivers fit behind one trait
/// object.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// One thread's connection to its harness.
///
/// Owned by the thread's task, which is the only caller, so a session never
/// runs two turns at once.
pub trait DriverSession: Send + 'static {
    /// Discovery found an installed release that cannot drive another prompt.
    fn harness_update_needed(&self) -> bool {
        false
    }

    /// Native activity and driver notices between turns. An idle frame cannot start a turn.
    fn next_native_events(&mut self) -> BoxFuture<'_, Vec<ThreadEvent>> {
        Box::pin(std::future::pending())
    }

    /// The requested mode or the closest narrower mode the driver can run.
    fn supported_permission_mode(&self, _requested: PermissionMode) -> Option<PermissionMode> {
        None
    }

    /// Applies a mode while no turn is running, if the driver has a live process.
    /// Returns a proposed narrower mode if the harness declined the request.
    /// During a turn, drivers receive changes through [`Turn::permission_mode_updates`].
    fn apply_permission_mode(
        &mut self,
        _mode: PermissionMode,
    ) -> BoxFuture<'_, Result<Option<PermissionMode>, DriverError>> {
        Box::pin(async {
            Err(DriverError::new(
                "the driver cannot apply a permission mode while idle",
            ))
        })
    }

    /// Runs one turn and returns why it stopped.
    ///
    /// The future may be dropped before it finishes: if the turn was cancelled
    /// and the session has not returned within the engine's grace period, the
    /// engine drops the future, retires the session and ends the turn itself.
    ///
    /// The [`Turn`] may be moved into a task of the session's own, such as a
    /// stdout reader. Once the turn has ended, whatever is still sent through
    /// it is ignored, and a permission request made then resolves as
    /// cancelled.
    fn run_turn(
        &mut self,
        prompt: Prompt,
        turn: Turn,
    ) -> BoxFuture<'_, Result<StopReason, DriverError>>;
}

/// What the person sent to start a turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    pub text: String,
    pub origin: Option<EngineMessageSource>,
}

pub(crate) const WAKE_FRAMING: &str = "avcode is delivering results from delegated threads.\n";

impl Prompt {
    pub fn person(text: String) -> Self {
        Self { text, origin: None }
    }

    pub fn framed_text(&self) -> std::borrow::Cow<'_, str> {
        match self.origin {
            Some(EngineMessageSource::DelegatedAssignment { .. }) => format!(
                "avcode is delivering an assignment from your parent thread.\n{}",
                self.text
            )
            .into(),
            Some(EngineMessageSource::DelegationResults { .. }) => {
                format!("{WAKE_FRAMING}{}", self.text).into()
            }
            Some(_) => format!("avcode wrote this message.\n{}", self.text).into(),
            None => self.text.as_str().into(),
        }
    }
}

/// A driver failed. The turn ends with [`StopReason::Failed`] and this
/// message as its detail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriverError {
    message: String,
    pub(crate) failure: Option<TurnFailure>,
}

impl DriverError {
    pub fn new(message: impl Into<String>) -> Self {
        Self::classified(message, None)
    }

    pub(crate) fn classified(message: impl Into<String>, failure: Option<TurnFailure>) -> Self {
        Self {
            message: message.into(),
            failure,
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
    mode: watch::Receiver<PermissionMode>,
    wake_receipt: bool,
    choice: ModelChoice,
}

/// What a tool call would do and what a thread grant would cover.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PermissionDetails {
    pub kind: ToolKind,
    /// All affected paths. Relative paths are relative to the thread's folder.
    pub paths: Vec<String>,
    /// A driver-chosen name for the tool or command, scoped to the thread.
    pub grant: Option<String>,
    /// Whether avcode supplies the permission policy for this request.
    pub engine_decides: bool,
    /// The native subagent whose tool requires the decision.
    pub subagent: Option<String>,
    pub target: Option<avcode_events::PermissionTarget>,
}

#[derive(Debug)]
pub(crate) struct PermissionRequest {
    pub(crate) tool_call: ToolCallId,
    pub(crate) options: Vec<PermissionOption>,
    pub(crate) reply: oneshot::Sender<PermissionOutcome>,
    pub(crate) key: Option<String>,
    pub(crate) details: PermissionDetails,
}

#[derive(Debug)]
pub(crate) struct AskedQuestion {
    pub(crate) question: QuestionRequest,
    pub(crate) form: Option<QuestionForm>,
    pub(crate) key: String,
    pub(crate) reply: oneshot::Sender<QuestionOutcome>,
}

/// What a driver sends to the thread task during a turn.
#[derive(Debug)]
pub(crate) enum TurnOutput {
    Event(ThreadEvent),
    NativeToolsContinue(Vec<String>),
    Delegation(Invocation),
    PromptDispatched,
    PromptAccepted,
    HarnessSessionId {
        id: String,
        replaced: bool,
        saved: oneshot::Sender<()>,
    },
    Permission(PermissionRequest),
    PermissionWithdrawn(String),
    Question(AskedQuestion),
    QuestionWithdrawn(String),
    QuestionsEnded(oneshot::Sender<()>),
    PermissionMode {
        requested: PermissionMode,
        proposed: PermissionMode,
        hold: oneshot::Sender<PermissionMode>,
    },
}

impl Turn {
    pub(crate) fn new(
        output: mpsc::UnboundedSender<TurnOutput>,
        cancel: watch::Receiver<bool>,
        mode: watch::Receiver<PermissionMode>,
    ) -> Self {
        Self {
            output,
            cancel,
            mode,
            wake_receipt: false,
            choice: ModelChoice::default(),
        }
    }

    pub(crate) fn with_model_choice(mut self, choice: ModelChoice) -> Self {
        self.choice = choice;
        self
    }

    /// The person's model choice for this turn. A driver passes what is set
    /// to its harness before the prompt and leaves the rest to the harness.
    /// When the harness refuses a value, the driver emits
    /// [`ThreadEvent::ModelChoiceRefused`] and runs the turn without it.
    pub fn model_choice(&self) -> &ModelChoice {
        &self.choice
    }

    pub(crate) fn with_wake_receipt(mut self, requested: bool) -> Self {
        self.wake_receipt = requested;
        self
    }

    /// Calls the engine's tool service with the identity of this turn.
    pub async fn delegation(&self, call: DelegationCall) -> DelegationReply {
        self.submit_delegation(call)
            .await
            .unwrap_or_else(|_| Err(error(DelegationErrorCode::NoActiveTurn)))
    }

    pub(crate) fn submit_delegation(
        &self,
        call: DelegationCall,
    ) -> oneshot::Receiver<DelegationReply> {
        let (reply, answer) = oneshot::channel();
        let _ = self.output.send(TurnOutput::Delegation(Invocation {
            call,
            reply: Caller::Driver(reply),
        }));
        answer
    }

    /// The driver accepted the current prompt. The engine uses this receipt
    /// to mark a wake as delivered.
    pub fn acknowledge_prompt(&self) {
        if self.wake_receipt {
            let _ = self.output.send(TurnOutput::PromptAccepted);
        }
    }

    pub(crate) fn dispatch_prompt(&self) {
        if self.wake_receipt {
            let _ = self.output.send(TurnOutput::PromptDispatched);
        }
    }

    /// The current effective mode. Read it before starting harness work.
    pub fn permission_mode(&self) -> PermissionMode {
        *self.mode.borrow()
    }

    /// Live effective mode changes. Read the latest value before sending settings.
    pub fn permission_mode_updates(&self) -> watch::Receiver<PermissionMode> {
        self.mode.clone()
    }

    /// Reports a mode announced by the harness and returns what it must hold.
    pub async fn report_permission_mode(
        &self,
        requested: PermissionMode,
    ) -> Result<PermissionMode, DriverError> {
        self.report_permission_fallback(requested, requested).await
    }

    /// Reports that the harness could not hold the requested mode and proposes a narrower one.
    pub async fn report_permission_fallback(
        &self,
        requested: PermissionMode,
        proposed: PermissionMode,
    ) -> Result<PermissionMode, DriverError> {
        let (hold, reply) = oneshot::channel();
        let _ = self.output.send(TurnOutput::PermissionMode {
            requested,
            proposed,
            hold,
        });
        reply
            .await
            .map_err(|_| DriverError::new("the turn stopped while setting its permission mode"))
    }

    /// Records a thread event. It is numbered, appended to the thread log and
    /// published in the order of the calls. Never blocks.
    pub fn emit(&self, event: ThreadEvent) {
        // The receiver lives as long as the turn; an error means the engine is
        // shutting down and nobody is left to tell.
        let _ = self.output.send(TurnOutput::Event(event));
    }

    pub(crate) fn keep_native_tools_open(&self, ids: Vec<String>) {
        if !ids.is_empty() {
            let _ = self.output.send(TurnOutput::NativeToolsContinue(ids));
        }
    }

    /// Saves the harness session id before processing more output.
    /// The driver receives this id when opening the thread after a restart.
    pub async fn report_harness_session_id(&self, id: String) -> Result<(), DriverError> {
        self.save_harness_session(id, false).await
    }

    pub(crate) async fn replace_harness_session(&self, id: String) -> Result<(), DriverError> {
        self.save_harness_session(id, true).await
    }

    async fn save_harness_session(&self, id: String, replaced: bool) -> Result<(), DriverError> {
        let (saved, ack) = oneshot::channel();
        let _ = self.output.send(TurnOutput::HarnessSessionId {
            id,
            replaced,
            saved,
        });
        ack.await
            .map_err(|_| DriverError::new("the turn stopped while saving the harness session"))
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
        self.request_permission_with_details(tool_call, options, None, PermissionDetails::default())
    }

    pub fn request_permission_with_key(
        &self,
        tool_call: ToolCallId,
        options: Vec<PermissionOption>,
        key: String,
    ) -> PermissionReply {
        self.request_permission_with_details(
            tool_call,
            options,
            Some(key),
            PermissionDetails::default(),
        )
    }

    /// Requests a decision from the engine. Offer once-only options for
    /// automatic answers, and use a key if the harness can withdraw the request.
    /// If the person picks AllowAlways, send a once-only answer to the harness.
    /// The engine records the grant and handles its future uses.
    pub fn request_permission_with_details(
        &self,
        tool_call: ToolCallId,
        options: Vec<PermissionOption>,
        key: Option<String>,
        details: PermissionDetails,
    ) -> PermissionReply {
        let (reply, answer) = oneshot::channel();
        let _ = self.output.send(TurnOutput::Permission(PermissionRequest {
            tool_call,
            options,
            reply,
            key,
            details,
        }));
        PermissionReply { answer }
    }

    pub fn withdraw_permission(&self, key: String) {
        let _ = self.output.send(TurnOutput::PermissionWithdrawn(key));
    }

    /// Asks the person a question while the driver keeps reading the harness.
    pub fn request_question(&self, key: String, question: QuestionRequest) -> QuestionReply {
        QuestionReply(self.ask_question(key, question, None))
    }

    pub(crate) fn ask_question(
        &self,
        key: String,
        question: QuestionRequest,
        form: Option<QuestionForm>,
    ) -> oneshot::Receiver<QuestionOutcome> {
        let (reply, answer) = oneshot::channel();
        let _ = self.output.send(TurnOutput::Question(AskedQuestion {
            question,
            form,
            key,
            reply,
        }));
        answer
    }

    pub fn withdraw_question(&self, key: String) {
        let _ = self.output.send(TurnOutput::QuestionWithdrawn(key));
    }

    pub(crate) async fn end_questions(&self) {
        let (done, receipt) = oneshot::channel();
        let _ = self.output.send(TurnOutput::QuestionsEnded(done));
        let _ = receipt.await;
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

/// Resolves when the person answers or the question stops waiting.
#[derive(Debug)]
pub struct QuestionReply(oneshot::Receiver<QuestionOutcome>);

impl Future for QuestionReply {
    type Output = QuestionOutcome;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.0)
            .poll(cx)
            .map(|answer| answer.unwrap_or(QuestionOutcome::TurnEnded))
    }
}
