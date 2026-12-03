//! Applies delegation writes on the task that owns the thread log.

use avcode_events::{
    DelegationError, DelegationErrorCode as Code, EngineMessageSource, PermissionMode, Seq,
    StopReason, ThreadEvent, TurnId,
};
use tokio::sync::oneshot;

use crate::delegation::channel::{Journal, Notice, Origin, TurnPort, WakeOrder};
use crate::delegation::policy::error;
use crate::delegation::result::AnswerExcerpt;
use crate::driver::PermissionRequest;
use crate::thread_log::{LogError, recording::ThreadLogRecorder};

use super::{ThreadAction, ThreadTask};

impl ThreadAction {
    pub(super) fn internal(&self) -> bool {
        matches!(
            self,
            Self::Journal(_)
                | Self::Wake(_)
                | Self::Fence(_)
                | Self::Retire
                | Self::SubtreeBarrier(_)
                | Self::RecordSubtreeStop(_)
                | Self::RecordRefusal(_)
                | Self::CancelDelegated(_)
                | Self::WithdrawDelegation(_)
        )
    }
}

pub(crate) async fn record_refusal(
    log: &mut ThreadLogRecorder,
    (event, recorded): (ThreadEvent, oneshot::Sender<()>),
) -> Result<(), LogError> {
    let result = log.record(event).await;
    let _ = recorded.send(());
    result
}

pub(crate) async fn record_subtree_stop(
    log: &mut ThreadLogRecorder,
    recorded: oneshot::Sender<Result<(), LogError>>,
) -> bool {
    let result = log.record(ThreadEvent::SubtreeStopRequested).await;
    let saved = result.is_ok();
    let _ = recorded.send(result);
    saved
}

impl Journal {
    pub(crate) async fn apply(
        self,
        log: &mut ThreadLogRecorder,
        active: Option<(TurnId, PermissionMode)>,
        wake_opening: Option<TurnId>,
    ) -> (Option<PermissionRequest>, bool) {
        let stops_subtree = self.stops_subtree();
        let outcome = match (self.authority, active) {
            (Some((expected, _)), started) if started.is_none_or(|(turn, _)| turn != expected) => {
                Err(error(Code::NoActiveTurn))
            }
            (Some((_, expected)), Some((_, mode))) if mode != expected => {
                Err(error(Code::PermissionCeiling))
            }
            _ => save(log, self.events, self.write, wake_opening).await,
        };
        let committed = outcome.is_ok();
        let approval = committed.then_some(self.approval).flatten();
        let _ = self.ack.send(outcome);
        (approval, committed && stops_subtree)
    }
}

async fn save(
    log: &mut ThreadLogRecorder,
    events: Vec<ThreadEvent>,
    write: avcode_storage::DelegationWrite,
    wake_opening: Option<TurnId>,
) -> Result<Option<TurnId>, DelegationError> {
    log.write_delegation(events, write)
        .await
        .map_err(|reason| {
            log::warn!("thread {}: could not save delegation: {reason}", log.id);
            error(Code::StorageUnavailable)
        })?;
    Ok(wake_opening)
}

impl ThreadTask {
    pub(super) async fn return_queued(&mut self) {
        let mut commands = Vec::new();
        while let Some(command) = self.inbox.recv().await {
            if !command.action.internal() {
                commands.push(command);
            }
        }
        if let Some(sender) = &self.delegation {
            let _ = sender.send(Notice::Retired(self.log.id.clone(), commands));
        }
    }

    pub(super) fn port(&self, turn: TurnId) -> Option<TurnPort> {
        let sender = self.delegation.clone()?;
        Some(TurnPort {
            origin: Origin {
                thread: self.log.id.clone(),
                turn,
            },
            sender,
        })
    }

    pub(super) async fn wake(&mut self, order: WakeOrder) -> Result<bool, LogError> {
        let WakeOrder {
            prompt,
            mut journal,
        } = order;
        let Some(EngineMessageSource::DelegationResults { wake, .. }) = &prompt.origin else {
            let _ = journal.ack.send(Err(error(Code::InvalidArgument)));
            return Ok(true);
        };
        if self.idle_permissions.is_waiting() {
            let _ = journal.ack.send(Err(error(Code::NoActiveTurn)));
            return Ok(true);
        }
        let saved = journal
            .write
            .ledger
            .wakes
            .iter_mut()
            .find(|saved| saved.id == *wake);
        let stop = self
            .stops
            .register_for_cohort(&self.log.id, saved.as_ref().map(|saved| saved.cohort));
        if !self.mode.prepare(&mut self.log).await? {
            let _ = journal.ack.send(Err(error(Code::PermissionCeiling)));
            return Ok(true);
        }
        let turn = TurnId(self.log.next_seq());
        for entry in &mut journal.events {
            if let ThreadEvent::DelegationWakeChanged(wake) = entry {
                wake.turn = Some(turn);
            }
        }
        if let Some(saved) = saved {
            saved.turn = Some(turn);
        }
        if let Err(failure) = self
            .log
            .write_delegation(journal.events, journal.write)
            .await
        {
            log::warn!("thread {}: could not claim a wake: {failure}", self.log.id);
            let _ = journal.ack.send(Err(error(Code::StorageUnavailable)));
            return Ok(true);
        }
        let _ = journal.ack.send(Ok(Some(turn)));
        self.run_prompt(prompt, turn, stop).await
    }

    pub(super) fn notify_end(&self, turn: TurnId, reason: StopReason, end: Option<Seq>) {
        if let Some(TurnPort { origin, sender }) = self.port(turn) {
            let _ = sender.send(Notice::Ended(
                origin,
                AnswerExcerpt::default().finish(reason, end),
            ));
        }
    }
}
