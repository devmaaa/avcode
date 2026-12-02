//! One task per running thread. It owns the driver session and numbers every
//! entry in the thread log.

use std::time::Duration;

use avcode_events::{
    ModelChoice, PermissionId, PermissionMode, PermissionOutcome, QuestionAnswer, QuestionId,
    RejectionKind, RequestId, Seq, ThreadEvent, TurnId,
};
use tokio::sync::{mpsc, oneshot};

use crate::delegation::channel::{DelegationSender, Journal, SubtreeBarrier, WakeOrder};
use crate::driver::{DriverSession, Prompt};
use crate::thread_log::LogError;
use crate::thread_log::recording::ThreadLogRecorder;
use crate::thread_mode::{SessionModes, ThreadMode};
use crate::turn_stop::{TurnStop, TurnStops};

pub(crate) mod background;
mod delegation;
mod idle_mode;
mod native;
mod prompt;
pub(crate) use delegation::{record_refusal, record_subtree_stop};

#[cfg(test)]
mod tests;

/// What the engine task forwards to a thread task.
#[derive(Debug)]
pub(crate) struct ThreadCommand {
    pub(crate) action: ThreadAction,
    pub(crate) request: Option<RequestId>,
    pub(crate) stop: Option<TurnStop>,
}

impl From<ThreadAction> for ThreadCommand {
    fn from(action: ThreadAction) -> Self {
        Self {
            action,
            request: None,
            stop: None,
        }
    }
}

#[derive(Debug)]
pub(crate) enum ThreadAction {
    Prompt {
        text: String,
        recorded: Option<TurnId>,
    },
    #[cfg(test)]
    Cancel,
    StopBackground,
    SubtreeBarrier(SubtreeBarrier),
    RecordSubtreeStop(oneshot::Sender<Result<(), LogError>>),
    RecordRefusal(Box<(ThreadEvent, oneshot::Sender<()>)>),
    CancelDelegated(TurnId),
    WithdrawDelegation(String),
    Journal(Box<Journal>),
    Wake(Box<WakeOrder>),
    Assignment {
        prompt: Prompt,
        turn: TurnId,
    },
    AnswerPermission {
        id: PermissionId,
        outcome: PermissionOutcome,
        reviewed_through: Option<Seq>,
        #[cfg(any(test, feature = "test-support"))]
        fixture_permission: bool,
    },
    ReadPermissionReview {
        id: PermissionId,
        seq: Seq,
    },
    AnswerQuestion {
        id: QuestionId,
        answer: QuestionAnswer,
    },
    Replay {
        after: Option<Seq>,
    },
    SetPermissionMode(PermissionMode),
    SetModelChoice(ModelChoice),
    Fence(oneshot::Sender<()>),
    Retire,
}

pub(crate) struct ThreadTask {
    session: Option<Box<dyn DriverSession>>,
    inbox: mpsc::UnboundedReceiver<ThreadCommand>,
    log: ThreadLogRecorder,
    mode: ThreadMode,
    cancel_grace: Duration,
    idle_timeout: Duration,
    background: background::BackgroundWork,
    async_questions: crate::questions::PendingQuestions,
    idle_permissions: crate::permissions::PendingPermissions,
    delegation: Option<DelegationSender>,
    stops: TurnStops,
}

impl ThreadTask {
    pub(crate) fn new(
        session: Box<dyn DriverSession>,
        inbox: mpsc::UnboundedReceiver<ThreadCommand>,
        log: ThreadLogRecorder,
        mode: ThreadMode,
        cancel_grace: Duration,
    ) -> Self {
        Self {
            session: Some(session),
            inbox,
            log,
            mode,
            cancel_grace,
            idle_timeout: Duration::from_secs(5 * 60),
            background: background::BackgroundWork::default(),
            async_questions: crate::questions::PendingQuestions::default(),
            idle_permissions: crate::permissions::PendingPermissions::default(),
            delegation: None,
            stops: TurnStops::default(),
        }
    }

    pub(crate) fn with_stops(mut self, stops: TurnStops) -> Self {
        self.stops = stops;
        self
    }

    pub(crate) fn with_idle_timeout(mut self, timeout: Duration) -> Self {
        self.idle_timeout = timeout;
        self
    }

    pub(crate) fn with_delegation(mut self, sender: DelegationSender) -> Self {
        self.delegation = Some(sender);
        self
    }

    pub(crate) async fn run(mut self) {
        let mut changed = self.mode.tree_changes();
        let first = self.inbox.try_recv().ok();
        let mut step = self.step(first).await;
        loop {
            match step {
                Ok(true) => {}
                Ok(false) => {
                    self.inbox.close();
                    drop(self.session.take());
                    self.return_queued().await;
                    break;
                }
                Err(error) => {
                    self.log.cancel_pending_review_reply();
                    self.stop_on_save_error(&error).await;
                    return;
                }
            }
            let Some(next) = self.next_step(&mut changed).await else {
                break;
            };
            step = next;
        }
        self.log.cancel_pending_review_reply();
        log::debug!("thread {} stopped", self.log.id);
    }

    async fn next_step(
        &mut self,
        changed: &mut tokio::sync::watch::Receiver<()>,
    ) -> Option<Result<bool, LogError>> {
        let step = tokio::select! {
            biased;
            Ok(()) = changed.changed() => self.step(None).await,
            command = self.inbox.recv() => self.step(Some(command?)).await,
            () = self.log.finish_permission_read() => Ok(true),
            output = native::next(&mut self.session) => self.record_idle(output).await,
            () = tokio::time::sleep(self.idle_timeout),
                if self.can_retire() => Ok(false),
        };
        Some(step)
    }

    fn can_retire(&self) -> bool {
        !self.background.is_known()
            && !self.async_questions.is_waiting()
            && !self.idle_permissions.is_waiting()
    }

    async fn stop_on_save_error(&mut self, error: &LogError) {
        self.inbox.close();
        drop(self.session.take());
        self.log.reject_on_save_error(error).await;
        self.log.save_failed(error).await;
        self.reject_queued(
            RejectionKind::Storage,
            "the previous turn stopped while saving",
        )
        .await;
    }

    async fn step(&mut self, command: Option<ThreadCommand>) -> Result<bool, LogError> {
        self.log.request = command.as_ref().and_then(|command| command.request);
        if let Some(session) = self.session.as_deref() {
            self.mode.supported = SessionModes::read(session);
        }
        let previous = self.mode.effective();
        self.mode
            .clamp_to_parent(&mut self.log, Some(&mut self.idle_permissions))
            .await?;
        let (action, stop) =
            command.map_or((None, None), |command| (Some(command.action), command.stop));
        match action {
            Some(ThreadAction::Prompt { text, recorded }) => {
                return self
                    .start_prompt(Prompt::person(text), recorded, stop)
                    .await;
            }
            Some(ThreadAction::Assignment { prompt, turn }) => {
                return self.start_prompt(prompt, Some(turn), stop).await;
            }
            Some(ThreadAction::Wake(order)) => return self.wake(*order).await,
            Some(ThreadAction::Journal(journal)) => {
                journal.apply(&mut self.log, None, None).await;
            }
            Some(ThreadAction::SubtreeBarrier(barrier)) => {
                barrier.wait().await;
            }
            Some(ThreadAction::RecordSubtreeStop(recorded)) => {
                record_subtree_stop(&mut self.log, recorded).await;
            }
            Some(ThreadAction::RecordRefusal(record)) => {
                record_refusal(&mut self.log, *record).await?;
            }
            Some(ThreadAction::CancelDelegated(_) | ThreadAction::WithdrawDelegation(_)) => {}
            Some(action) => {
                if !self.idle_command(action).await? {
                    return Ok(false);
                }
            }
            None => {}
        }
        let result = self.sync_idle_mode(previous).await?;
        if !result {
            self.idle_permissions.cancel(&mut self.log).await?;
        }
        self.log.complete_command();
        self.log.request = None;
        Ok(result)
    }

    async fn idle_command(&mut self, action: ThreadAction) -> Result<bool, LogError> {
        match action {
            ThreadAction::SetPermissionMode(requested) => {
                self.mode
                    .set(&mut self.log, requested, Some(&mut self.idle_permissions))
                    .await?;
            }
            ThreadAction::SetModelChoice(choice) => {
                self.log.choose_model(choice).await?;
            }
            #[cfg(test)]
            ThreadAction::Cancel => {
                self.log
                    .reject(RejectionKind::NoTurnRunning, "no turn is running")
                    .await;
            }
            ThreadAction::StopBackground => self.stop_background().await?,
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
                self.idle_permissions
                    .answer(
                        &mut self.log,
                        &id,
                        outcome,
                        reviewed_through,
                        &mut self.mode,
                    )
                    .await?;
            }
            ThreadAction::AnswerQuestion { id, answer } => {
                self.async_questions
                    .answer(&mut self.log, &id, answer)
                    .await?;
            }
            ThreadAction::ReadPermissionReview { id, seq } => {
                self.log.read_permission_review(id, seq);
            }
            ThreadAction::Replay { after } => self.log.replay(after).await,
            ThreadAction::Fence(done) => {
                let _ = done.send(());
            }
            ThreadAction::Retire => {
                self.idle_permissions.cancel(&mut self.log).await?;
                std::mem::take(&mut self.async_questions)
                    .end(&mut self.log)
                    .await?;
                drop(self.session.take());
                return Ok(false);
            }
            _ => {}
        }
        Ok(true)
    }

    async fn reject_queued(&mut self, kind: RejectionKind, reason: &str) {
        while let Some(command) = self.inbox.recv().await {
            if !command.action.internal() {
                self.log.request = command.request;
                if kind != RejectionKind::Storage
                    && matches!(command.action, ThreadAction::AnswerQuestion { .. })
                {
                    self.log
                        .reject(
                            RejectionKind::QuestionNotWaiting,
                            crate::questions::NO_QUESTION,
                        )
                        .await;
                } else {
                    self.log.reject(kind, reason).await;
                }
            }
        }
    }
}
