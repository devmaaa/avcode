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
            delegation: None,
            stops: TurnStops::default(),
        }
    }

    pub(crate) fn with_stops(mut self, stops: TurnStops) -> Self {
        self.stops = stops;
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
                    self.return_queued().await;
                    break;
                }
                Err(error) => {
                    self.stop_on_save_error(&error).await;
                    return;
                }
            }
            step = tokio::select! {
                biased;
                Ok(()) = changed.changed() => self.step(None).await,
                command = self.inbox.recv() => match command {
                    Some(command) => self.step(Some(command)).await,
                    None => break,
                },
                events = native::next(&mut self.session) => self.record_native(events).await,
            };
        }
        log::debug!("thread {} stopped", self.log.id);
    }

    async fn stop_on_save_error(&mut self, error: &LogError) {
        self.inbox.close();
        drop(self.session.take());
        if self.log.request.is_some() {
            self.log.reject(error.kind, &error.to_string()).await;
        }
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
        self.mode.clamp_to_parent(&mut self.log, None).await?;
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
            Some(ThreadAction::SetPermissionMode(requested)) => {
                self.mode.set(&mut self.log, requested, None).await?;
            }
            Some(ThreadAction::SetModelChoice(choice)) => {
                self.log.choose_model(choice).await?;
            }
            #[cfg(test)]
            Some(ThreadAction::Cancel) => {
                self.log
                    .reject(RejectionKind::NoTurnRunning, "no turn is running")
                    .await;
            }
            Some(ThreadAction::AnswerPermission { .. }) => {
                self.log
                    .reject(
                        RejectionKind::PermissionNotWaiting,
                        "no permission request is waiting",
                    )
                    .await;
            }
            Some(ThreadAction::AnswerQuestion { .. }) => {
                self.log
                    .reject(
                        RejectionKind::QuestionNotWaiting,
                        crate::questions::NO_QUESTION,
                    )
                    .await;
            }
            Some(ThreadAction::Replay { after }) => self.log.replay(after).await,
            Some(ThreadAction::Fence(done)) => {
                let _ = done.send(());
            }
            Some(ThreadAction::Retire) => {
                drop(self.session.take());
                return Ok(false);
            }
            None => {}
        }
        let result = self.sync_idle_mode(previous).await?;
        self.log.request = None;
        Ok(result)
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
