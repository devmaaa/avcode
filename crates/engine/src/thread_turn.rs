//! Drives a running turn and frames it with the person's message and turn end.

use std::time::Duration;

use avcode_events::{
    DelegationErrorCode, EngineMessageSource, QuestionAnswer, QuestionId, RejectionKind,
    StopOrigin, StopReason, ThreadEvent, TurnId,
};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

use crate::delegation::channel::{Invocation, Journal, Notice, TurnPort, TurnStart};
use crate::delegation::policy::error;
use crate::delegation::result::AnswerExcerpt;
use crate::driver::output_budget::OutputBudget;
use crate::driver::{DriverError, DriverSession, PermissionRequest, Turn, TurnOutput};
use crate::permissions::PendingPermissions;
use crate::questions::{NO_QUESTION, PendingQuestions};
use crate::thread_log::LogError;
use crate::thread_log::recording::ThreadLogRecorder;
use crate::thread_mode::{ThreadMode, unsupported};
use crate::thread_task::background::BackgroundWork;
use crate::thread_task::{ThreadAction, ThreadCommand, record_subtree_stop};
use crate::tool_settlement::OpenTools;
#[cfg(test)]
use crate::turn_stop::RecorderBoundary;
use crate::turn_stop::TurnStop;

mod driver_events;
mod driver_lifetime;
mod output_queue;

use output_queue::OutputQueue;

enum TurnExit {
    Returned(Result<StopReason, DriverError>),
    ForcedStop,
    UnsupportedMode,
    StopOutputLimit,
}

enum AsyncAnswerReceipt {
    Unconfirmed,
    NotSent,
    Received,
}

impl AsyncAnswerReceipt {
    fn notice(&self) -> Option<&'static str> {
        match self {
            Self::Unconfirmed => {
                Some("Codex did not confirm receipt of the saved question answer.")
            }
            Self::NotSent => Some("The saved question answer was not sent to Codex."),
            Self::Received => None,
        }
    }
}

struct RunningTurn<'a> {
    log: &'a mut ThreadLogRecorder,
    mode: &'a mut ThreadMode,
    permissions: PendingPermissions,
    questions: PendingQuestions,
    async_questions: &'a mut PendingQuestions,
    async_answer_receipt: AsyncAnswerReceipt,
    stop: &'a TurnStop,
    cancel_grace: Duration,
    port: Option<TurnPort>,
    origin: Option<EngineMessageSource>,
    excerpt: AnswerExcerpt,
    open_tools: OpenTools,
    background: &'a mut BackgroundWork,
    stop_noted: bool,
}

pub(crate) async fn run(
    session: &mut Option<Box<dyn DriverSession>>,
    inbox: &mut mpsc::UnboundedReceiver<ThreadCommand>,
    log: &mut ThreadLogRecorder,
    mode: &mut ThreadMode,
    cancel_grace: Duration,
    (start, stop, async_questions, background): (
        TurnStart,
        &TurnStop,
        &mut PendingQuestions,
        &mut BackgroundWork,
    ),
) -> Result<bool, LogError> {
    let (output_tx, output_rx) = mpsc::unbounded_channel();
    let mut output = OutputQueue {
        inbox: output_rx,
        deferred: None,
    };
    let TurnStart { prompt, port } = start;
    let origin = prompt.origin.clone();
    let output_budget = OutputBudget::default();
    let driver_turn = Turn::new(output_tx, stop.driver_signal(), mode.updates())
        .with_output_budget(output_budget)
        .with_wake_receipt(matches!(
            origin,
            Some(EngineMessageSource::DelegationResults { .. })
        ))
        .with_reply_receipt(matches!(
            origin,
            Some(EngineMessageSource::AsyncQuestionAnswer)
        ))
        .with_model_choice(log.model_choice().clone());
    let mut active = RunningTurn {
        log,
        mode,
        permissions: PendingPermissions::default(),
        questions: PendingQuestions::default(),
        async_questions,
        async_answer_receipt: AsyncAnswerReceipt::Unconfirmed,
        stop,
        cancel_grace,
        port,
        origin,
        excerpt: AnswerExcerpt::default(),
        open_tools: OpenTools::default(),
        background,
        stop_noted: false,
    };
    let exit = {
        let (ended, completion) = oneshot::channel();
        let run = driver_lifetime::run(session, prompt, driver_turn, stop, cancel_grace, ended);
        let record = active.drive(inbox, &mut output, completion);
        tokio::pin!(run, record);
        tokio::select! {
            biased;
            () = &mut run => record.await?,
            outcome = &mut record => outcome?,
        }
    };
    let Some(exit) = exit else {
        return Ok(false);
    };
    active.finish_with_output(exit, session, output).await
}

impl RunningTurn<'_> {
    async fn finish_with_output(
        mut self,
        exit: TurnExit,
        session: &mut Option<Box<dyn DriverSession>>,
        mut output: OutputQueue,
    ) -> Result<bool, LogError> {
        self.stop.finish();
        // Close first to bound the drain even if the driver spawned a reader.
        output.inbox.close();
        self.note_stop().await?;
        let retired = matches!(
            exit,
            TurnExit::UnsupportedMode | TurnExit::ForcedStop | TurnExit::StopOutputLimit
        );
        if retired {
            drop(session.take());
        }
        if !matches!(exit, TurnExit::UnsupportedMode) {
            while let Some(out) = output.try_recv() {
                self.output(out, &mut output).await?;
            }
        }
        self.finish(exit, retired).await?;
        Ok(!retired)
    }

    async fn drive(
        &mut self,
        inbox: &mut mpsc::UnboundedReceiver<ThreadCommand>,
        output: &mut OutputQueue,
        mut completion: oneshot::Receiver<TurnExit>,
    ) -> Result<Option<TurnExit>, LogError> {
        let mut changed = self.mode.tree_changes();
        let mut stopping = self.stop.requests();
        let mut settled_pending = false;
        loop {
            self.note_stop().await?;
            if let Ok(exit) = completion.try_recv() {
                return Ok(Some(exit));
            }
            if !self.refresh_mode().await? {
                return Ok(Some(
                    completion.try_recv().unwrap_or(TurnExit::UnsupportedMode),
                ));
            }
            tokio::select! {
                biased;
                result = &mut completion => return Ok(result.ok()),
                () = driver_lifetime::wait_for_stop(&mut stopping), if !settled_pending => {
                    settled_pending = true;
                    self.end_pending().await?;
                }
                Ok(()) = changed.changed() => {}
                command = inbox.recv() => match command {
                    None => return Ok(None),
                    Some(command) => self.command(command).await?,
                },
                () = self.log.finish_permission_read() => {},
                Some(out) = output.recv() => {
                    #[cfg(test)]
                    self.stop.wait_at_selected_question(&out).await;
                    self.output(out, output).await?;
                },
            }
        }
    }

    async fn refresh_mode(&mut self) -> Result<bool, LogError> {
        self.mode
            .clamp_to_parent(self.log, Some(&mut self.permissions))
            .await?;
        Ok(self.mode.supported.resolve(self.mode.effective()).is_some())
    }

    async fn apply_policy(&mut self) -> Result<(), LogError> {
        if self.note_stop().await? {
            return self.permissions.cancel(self.log).await;
        }
        self.permissions
            .apply_policy(self.log, self.mode, None)
            .await
    }

    /// Writes the fact that a stop reached this turn, once, whatever asked
    /// for it: the first time the turn sees the stop signal, and at the
    /// latest before its end is saved. A stop that arrives after the driver
    /// returned is refused by the signal and writes nothing.
    async fn note_stop(&mut self) -> Result<bool, LogError> {
        if !self.stop_noted && self.stop.cancelled() {
            self.log.record(ThreadEvent::TurnStopRequested).await?;
            self.stop_noted = true;
        }
        Ok(self.stop_noted)
    }

    async fn end_pending(&mut self) -> Result<(), LogError> {
        self.note_stop().await?;
        self.questions.end(self.log).await?;
        self.permissions.cancel(self.log).await
    }

    async fn command(&mut self, command: ThreadCommand) -> Result<(), LogError> {
        #[cfg(test)]
        self.stop.wait_at_recorder(RecorderBoundary::Command).await;
        self.log.request = command.request;
        self.note_stop().await?;
        match command.action {
            ThreadAction::Prompt { .. }
            | ThreadAction::Assignment { .. }
            | ThreadAction::StopBackground => {
                self.log
                    .reject(RejectionKind::TurnRunning, "a turn is already running")
                    .await;
            }
            #[cfg(test)]
            ThreadAction::Cancel => self.stop.stop(StopOrigin::Person),
            ThreadAction::SubtreeBarrier(barrier) => {
                self.stop_subtree_when(barrier.wait().await);
            }
            ThreadAction::RecordSubtreeStop(recorded) => {
                let stopped = record_subtree_stop(self.log, recorded).await;
                self.stop_subtree_when(stopped);
            }
            ThreadAction::RecordRefusal(record) => {
                crate::thread_task::record_refusal(self.log, *record).await?;
            }
            ThreadAction::CancelDelegated(turn) => self.stop_assignment(turn),
            ThreadAction::WithdrawDelegation(key) => {
                self.permissions.withdraw(self.log, &key).await?;
            }
            ThreadAction::Journal(journal) => self.apply_journal(*journal).await?,
            ThreadAction::Wake(order) => {
                let _ = order
                    .journal
                    .ack
                    .send(Err(error(DelegationErrorCode::NoActiveTurn)));
            }
            ThreadAction::AnswerPermission {
                id,
                outcome,
                reviewed_through,
                #[cfg(any(test, feature = "test-support"))]
                fixture_permission,
            } => {
                #[cfg(any(test, feature = "test-support"))]
                let reviewed_through =
                    self.log
                        .fixture_permission_version(&id, reviewed_through, fixture_permission);
                self.answer_permission(&id, outcome, reviewed_through)
                    .await?;
            }
            ThreadAction::AnswerQuestion { id, answer } => {
                self.answer_question(&id, answer).await?;
            }
            ThreadAction::ReadPermissionReview { id, seq } => {
                self.log.read_permission_review(id, seq);
            }
            ThreadAction::Replay { after } => self.log.replay(after).await,
            ThreadAction::SetPermissionMode(requested) => {
                self.mode
                    .set(self.log, requested, Some(&mut self.permissions))
                    .await?;
            }
            ThreadAction::SetModelChoice(choice) => self.log.choose_model(choice).await?,
            ThreadAction::Fence(done) => {
                let _ = done.send(());
            }
            ThreadAction::Retire => {}
        }
        self.log.complete_command();
        self.log.request = None;
        Ok(())
    }

    async fn answer_permission(
        &mut self,
        id: &avcode_events::PermissionId,
        outcome: avcode_events::PermissionOutcome,
        reviewed_through: Option<avcode_events::Seq>,
    ) -> Result<(), LogError> {
        self.apply_policy().await?;
        self.permissions
            .answer(self.log, id, outcome, reviewed_through, self.mode)
            .await?;
        self.apply_policy().await
    }

    async fn answer_question(
        &mut self,
        id: &QuestionId,
        answer: QuestionAnswer,
    ) -> Result<(), LogError> {
        if id.is_asynchronous() {
            return self.async_questions.answer(self.log, id, answer).await;
        }
        if !self.stop.running() {
            self.log
                .reject(RejectionKind::QuestionNotWaiting, NO_QUESTION)
                .await;
            return Ok(());
        }
        self.questions.answer(self.log, id, answer).await
    }

    fn stop_subtree_when(&self, stopped: bool) {
        if stopped {
            self.stop.stop(StopOrigin::SubtreeStop);
        }
    }

    fn stop_assignment(&self, turn: TurnId) {
        if self
            .port
            .as_ref()
            .is_some_and(|port| port.origin.turn == turn)
        {
            self.stop.stop(StopOrigin::CancelledDelegation);
        }
    }

    async fn apply_journal(&mut self, journal: Journal) -> Result<(), LogError> {
        let turn = self
            .port
            .as_ref()
            .filter(|_| self.stop.running())
            .map(|port| (port.origin.turn, self.mode.effective()));
        let (approval, stop) = journal.apply(self.log, turn, None).await;
        self.stop_subtree_when(stop);
        if let Some(approval) = approval {
            let stopping = self.note_stop().await?;
            self.permissions
                .ask(self.log, approval, self.mode, stopping)
                .await?;
        }
        Ok(())
    }

    async fn output(
        &mut self,
        output: TurnOutput,
        queue: &mut OutputQueue,
    ) -> Result<(), LogError> {
        // A driver can produce stop-dependent output while the recorder is
        // waiting on another write. A receipt or settlement follows the stop.
        let stopping = self.note_stop().await?;
        match output {
            TurnOutput::Flush(flushed) => {
                let _ = flushed.send(());
            }
            TurnOutput::Event(event) => self.record_event(event, queue).await?,
            TurnOutput::BoundedEvent(event, _reservation) => {
                self.record_event(event, queue).await?;
            }
            TurnOutput::RootToolsContinue(ids) => {
                self.open_tools.keep_root_open(&ids);
                self.background.keep_tools(ids);
            }
            TurnOutput::NativeToolsContinue(ids) => {
                self.open_tools.keep_native_open(&ids);
                self.background.keep_natives(&ids);
                self.log
                    .record(ThreadEvent::NativeWorkContinues { ids })
                    .await?;
            }
            TurnOutput::Delegation(invoke) => self.forward_delegation(invoke),
            TurnOutput::PromptAccepted => self.notice_wake(Notice::WakeAccepted),
            TurnOutput::PromptNotTakenUp => {
                self.notice_wake(Notice::WakeNotTakenUp);
                self.async_answer_receipt = AsyncAnswerReceipt::NotSent;
            }
            TurnOutput::PromptDispatched(saved) => {
                self.notice_wake(|origin, wake| Notice::WakeDispatched(origin, wake, saved));
            }
            TurnOutput::WakeReceiptCandidates(done) => {
                self.notice_delegation(|port| {
                    Notice::WakeReceiptCandidates(port.origin.thread.clone(), done)
                });
            }
            TurnOutput::ConfirmedWakeReceipts(ids) => {
                self.notice_delegation(|port| {
                    Notice::ConfirmedWakeReceipts(port.origin.thread.clone(), ids)
                });
            }
            TurnOutput::Permission(request) => self.ask_permission(request).await?,
            TurnOutput::PermissionWithdrawn(key) => {
                self.permissions.withdraw(self.log, &key).await?;
            }
            TurnOutput::Question(request) => {
                self.questions.ask(self.log, request, stopping).await?;
            }
            TurnOutput::AsyncQuestion(request) => {
                self.async_questions
                    .ask_async(self.log, request, stopping)
                    .await?;
            }
            TurnOutput::AsyncQuestionsClosed => {
                std::mem::take(self.async_questions).end(self.log).await?;
            }
            TurnOutput::AsyncAnswerReceived => {
                self.async_answer_receipt = AsyncAnswerReceipt::Received;
            }
            TurnOutput::QuestionWithdrawn(key) => {
                self.questions.withdraw(self.log, &key).await?;
            }
            TurnOutput::QuestionsEnded(done) => {
                self.questions.end(self.log).await?;
                let _ = done.send(());
            }
            TurnOutput::HarnessSessionId {
                id,
                replaced,
                saved,
            } => {
                self.log.save_harness_session_id(id, replaced).await?;
                let _ = saved.send(());
            }
            TurnOutput::PermissionMode {
                requested,
                proposed,
                hold,
            } => {
                let effective = self
                    .mode
                    .reported(self.log, requested, proposed, Some(&mut self.permissions))
                    .await?;
                let _ = hold.send(effective);
            }
        }
        Ok(())
    }

    fn forward_delegation(&self, invoke: Invocation) {
        if let Some(port) = &self.port
            && self.stop.running()
        {
            let _ = port
                .sender
                .send(Notice::Invoke(port.origin.clone(), invoke));
        } else {
            invoke
                .reply
                .send(Err(error(DelegationErrorCode::NoActiveTurn)));
        }
    }

    async fn ask_permission(&mut self, mut request: PermissionRequest) -> Result<(), LogError> {
        #[cfg(test)]
        self.stop
            .wait_at_recorder(RecorderBoundary::Permission)
            .await;
        if request.details.grant.as_deref() == Some(crate::delegation::GRANT) {
            request.details.grant = None;
        }
        if request.details.kind == avcode_events::ToolKind::Delegate {
            request.details.engine_decides = false;
        }
        let stopping = self.note_stop().await?;
        self.permissions
            .ask(self.log, request, self.mode, stopping)
            .await
    }

    fn notice_wake(
        &self,
        notice: impl FnOnce(crate::delegation::channel::Origin, avcode_events::WakeId) -> Notice,
    ) {
        if let Some(port) = &self.port
            && let Some(EngineMessageSource::DelegationResults { wake, .. }) = &self.origin
        {
            let _ = port.sender.send(notice(port.origin.clone(), wake.clone()));
        }
    }

    fn notice_delegation(&self, notice: impl FnOnce(&TurnPort) -> Notice) {
        if let Some(port) = &self.port {
            let _ = port.sender.send(notice(port));
        }
    }

    async fn finish(mut self, exit: TurnExit, retiring: bool) -> Result<(), LogError> {
        self.end_pending().await?;
        if retiring {
            std::mem::take(self.async_questions).end(self.log).await?;
        }
        if matches!(self.origin, Some(EngineMessageSource::AsyncQuestionAnswer))
            && let Some(text) = self.async_answer_receipt.notice()
        {
            self.log
                .record(ThreadEvent::EngineNotice { text: text.into() })
                .await?;
        }
        let (mut reason, detail, mut failure) = match exit {
            TurnExit::Returned(Ok(reason)) => (reason, None, None),
            TurnExit::Returned(Err(error)) => {
                (StopReason::Failed, Some(error.to_string()), error.failure)
            }
            TurnExit::UnsupportedMode => (
                StopReason::Failed,
                Some(unsupported(self.mode.effective())),
                None,
            ),
            TurnExit::StopOutputLimit => (
                StopReason::Cancelled,
                Some(
                    "avcode stopped the harness after its remaining output reached the limit. Its output is incomplete."
                        .into(),
                ),
                None,
            ),
            TurnExit::ForcedStop => {
                log::warn!(
                    "thread {}: the driver did not stop within {:?} of a cancel",
                    self.log.id,
                    self.cancel_grace,
                );
                (
                    StopReason::Cancelled,
                    Some("the driver did not stop in time and was stopped by the engine".into()),
                    None,
                )
            }
        };
        if self.stop_noted {
            reason = StopReason::Cancelled;
            failure = None;
        }
        self.log
            .record_batch(self.open_tools.settle(reason).collect())
            .await?;
        let end = self.log.next_seq();
        let stop_origin = self.mode.has_parent().then(|| self.stop.origin()).flatten();
        let event = ThreadEvent::TurnEnd {
            failure,
            stop_origin,
            reason,
            detail,
        };
        let entry = self
            .log
            .end(event, !retiring, self.stop.end_commit())
            .await?;
        if retiring {
            self.log.publish_entry(entry).await;
        }
        if let Some(port) = self.port {
            let result = self.excerpt.finish(reason, Some(end));
            let _ = port.sender.send(Notice::Ended(port.origin, result));
        }
        Ok(())
    }
}
