//! Routes authenticated delegation calls and commits their thread log entries.

pub(super) mod control;
mod launch;
mod lookup;
mod recovery;
mod refusal;
mod start_child;
mod wake;

use avcode_events::{
    DelegationAnswer, DelegationCall, DelegationError, DelegationErrorCode as Code,
    DelegationRefusal, DelegationReply, EngineMessageSource, PermissionMode, ThreadEvent, ThreadId,
    TurnId,
};
use avcode_storage::{DelegationLedger, DelegationWrite, ThreadRecord};
use tokio::sync::oneshot;

use crate::delegation::ActiveTurn;
use crate::delegation::channel::{Invocation, Journal, Notice, Origin};
use crate::delegation::policy::{error, overview, refused, result_delivery};
use crate::driver::PermissionRequest;
use crate::thread_task::ThreadAction;
use avcode_events::WakeState;

use super::EngineTask;

impl EngineTask {
    pub(super) async fn delegation_notice(&mut self, notice: Notice) {
        match notice {
            Notice::Began(origin, source) => self.delegation_began(origin, source),
            Notice::Ended(origin, result) => self.delegation_ended(origin, result).await,
            Notice::Invoke(origin, invocation) => self.delegation_call(origin, invocation).await,
            Notice::Permission(parent, id, answer) => {
                self.delegation_permission(parent, id, answer).await;
            }
            Notice::WakeAccepted(origin, wake) => self.wake_accepted(origin, wake).await,
            Notice::WakeNotTakenUp(origin, wake) => {
                let _ = self
                    .record_wake_attempt(origin, wake, WakeState::Claimed)
                    .await;
            }
            Notice::WakeDispatched(origin, wake, saved) => {
                if !saved.is_closed() {
                    let _ = saved.send(
                        self.record_wake_attempt(origin, wake, WakeState::Dispatched)
                            .await,
                    );
                }
            }
            Notice::WakeReceiptCandidates(thread, done) => {
                let _ = done.send(self.wake_receipt_candidates(&thread));
            }
            Notice::ConfirmedWakeReceipts(thread, ids) => {
                self.confirm_wake_receipts(&thread, &ids).await;
            }
            Notice::Retired(thread, commands) => self.resume_routing(thread, commands).await,
        }
    }

    fn delegation_began(&mut self, origin: Origin, source: Option<EngineMessageSource>) {
        let cohort = match source {
            Some(EngineMessageSource::DelegationResults { wake, .. }) => self
                .delegation
                .roots
                .get(&origin.thread)
                .and_then(|ledger| ledger.wakes.iter().find(|item| item.id == wake))
                .map_or(origin.turn, |wake| wake.cohort),
            _ => origin.turn,
        };
        self.tool_server_turn(&origin.thread, Some(origin.turn));
        self.delegation.active.insert(
            origin.thread,
            ActiveTurn {
                turn: origin.turn,
                cohort,
            },
        );
    }

    pub(super) async fn delegation_call(&mut self, origin: Origin, invocation: Invocation) {
        if let DelegationCall::Delegate(args) = invocation.call {
            self.request_delegation(origin, args, invocation.reply)
                .await;
            return;
        }
        let result = self.delegation_query(&origin, invocation.call).await;
        let delivery = match &result {
            Ok(
                DelegationAnswer::Status { delegation }
                | DelegationAnswer::Cancelled { delegation },
            ) => self
                .delegation
                .roots
                .get(&origin.thread)
                .and_then(|ledger| result_delivery(ledger, &delegation.id)),
            _ => None,
        };
        invocation.reply.send_query(result, delivery);
    }

    async fn delegation_query(&mut self, origin: &Origin, call: DelegationCall) -> DelegationReply {
        let (record, cohort) = self.delegation_origin(origin).await?;
        match call {
            DelegationCall::Capabilities => Ok(DelegationAnswer::Capabilities(
                self.capabilities(&record, cohort),
            )),
            DelegationCall::Status { delegation } => {
                let delegation = self.owned_status(&origin.thread, &delegation).await?;
                Ok(DelegationAnswer::Status { delegation })
            }
            DelegationCall::Cancel { delegation } => {
                let delegation = self.cancel_assignment(&origin.thread, &delegation).await?;
                Ok(DelegationAnswer::Cancelled { delegation })
            }
            _ => Err(error(Code::InvalidArgument)),
        }
    }

    async fn delegation_origin(
        &self,
        origin: &Origin,
    ) -> Result<(ThreadRecord, TurnId), DelegationError> {
        self.ensure_root_delegation_storage(&origin.thread)?;
        let active = self
            .delegation
            .active
            .get(&origin.thread)
            .filter(|active| active.turn == origin.turn)
            .ok_or_else(|| error(Code::NoActiveTurn))?;
        let record = self
            .store
            .thread(&origin.thread)
            .await
            .map_err(|_| error(Code::StorageUnavailable))?;
        if record.info.parent.is_some() {
            return Err(refused(Code::NoActiveTurn, DelegationRefusal::Depth));
        }
        if record.projection.archived || record.projection.turn_started_seq != Some(origin.turn.0) {
            return Err(error(Code::NoActiveTurn));
        }
        Ok((record, active.cohort))
    }

    fn ledger(&self, parent: &ThreadId) -> DelegationLedger {
        self.delegation
            .roots
            .get(parent)
            .cloned()
            .unwrap_or_default()
    }

    fn ensure_root_delegation_storage(&self, parent: &ThreadId) -> Result<(), DelegationError> {
        if !self.delegation.ledger_available || self.delegation.unavailable_roots.contains(parent) {
            return Err(error(Code::StorageUnavailable));
        }
        Ok(())
    }

    async fn journal(
        &mut self,
        parent: &ThreadId,
        write: DelegationWrite,
        events: Vec<ThreadEvent>,
        authority: Option<(TurnId, PermissionMode)>,
        approval: Option<PermissionRequest>,
    ) -> Result<(), DelegationError> {
        self.ensure_root_delegation_storage(parent)?;
        let requires_task = authority.is_some() || approval.is_some();
        if !events.is_empty()
            && let Some(Some(inbox)) = self.threads.get(parent)
        {
            let (ack, saved) = oneshot::channel();
            let journal = Journal {
                write: write.clone(),
                events: events.clone(),
                authority,
                approval,
                ack,
            };
            if inbox
                .send(ThreadAction::Journal(Box::new(journal)).into())
                .is_ok()
                && let Ok(outcome) = saved.await
            {
                if let Err(failure) = outcome {
                    if failure.code == Code::StorageUnavailable {
                        self.delegation_write_failed(parent, &failure.message);
                    }
                    return Err(failure);
                }
                self.delegation.roots.insert(parent.clone(), write.ledger);
                return Ok(());
            }
            // The task retired before applying the journal.
        }
        if requires_task {
            return Err(error(Code::NoActiveTurn));
        }
        self.store_ledger(parent, write, events).await
    }

    async fn store_ledger(
        &mut self,
        parent: &ThreadId,
        write: DelegationWrite,
        events: Vec<ThreadEvent>,
    ) -> Result<(), DelegationError> {
        self.ensure_root_delegation_storage(parent)?;
        let ledger = write.ledger.clone();
        let saved = if events.is_empty() {
            self.store
                .write_delegation(parent.clone(), Vec::new(), write)
                .await
        } else {
            self.store
                .append_delegation(parent.clone(), events, write)
                .await
        };
        saved.map_err(|failure| self.delegation_write_failed(parent, failure))?;
        self.delegation.roots.insert(parent.clone(), ledger);
        Ok(())
    }

    fn delegation_write_failed(
        &mut self,
        parent: &ThreadId,
        failure: impl std::fmt::Display,
    ) -> DelegationError {
        log::warn!("thread {parent}: could not save delegation ledger: {failure}");
        self.delegation.unavailable_roots.insert(parent.clone());
        self.delegation.ready.remove(parent);
        error(Code::StorageUnavailable)
    }

    async fn save_ledger(
        &mut self,
        parent: &ThreadId,
        ledger: DelegationLedger,
        events: Vec<ThreadEvent>,
    ) -> Result<(), DelegationError> {
        self.journal(parent, write(ledger), events, None, None)
            .await
    }
}

fn write(ledger: DelegationLedger) -> DelegationWrite {
    DelegationWrite {
        overview: overview(&ledger),
        ledger,
        child: None,
    }
}
