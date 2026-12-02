//! Claims result turns after earlier person commands and records delivery evidence.

use avcode_events::{
    DelegationErrorCode as Code, DelegationOutcome, DelegationState, DelegationWake, EngineEvent,
    EngineMessageSource, RejectionKind, RequestId, ThreadEvent, ThreadId, TurnId, WakeDeferral,
    WakeFailure, WakeId, WakeState,
};
use avcode_storage::DelegationLedger;
use tokio::sync::oneshot;

use crate::delegation::channel::{Journal, Origin, WakeOrder};
use crate::delegation::policy::{assignments, blocked_cohorts, cohort_mut, ready_cohort};
use crate::delegation::result::wake_text;
use crate::driver::Prompt;
use crate::engine_task::Rejection;
use crate::thread_task::ThreadAction;

use super::control::rejection;
use super::{EngineTask, write};

#[cfg(test)]
mod tests;

impl EngineTask {
    pub(in crate::engine_task) async fn next_automatic_wake(&mut self) {
        let Some(root) = self.delegation.ready.iter().next().cloned() else {
            return;
        };
        self.delegation.ready.remove(&root);
        if let Err(Rejection(_, reason)) = self.deliver(&root, false).await {
            log::warn!("thread {root}: could not deliver delegation results: {reason}");
        }
    }

    pub(in crate::engine_task) async fn deliver_command(
        &mut self,
        parent: ThreadId,
        request: Option<RequestId>,
    ) {
        match self.deliver(&parent, true).await {
            Ok(Some(wake)) => {
                self.publish(EngineEvent::DelegationResultsDeliveryAccepted {
                    parent,
                    wake,
                    request,
                })
                .await;
            }
            Ok(None) => {
                self.reject(
                    Some(parent),
                    request,
                    Rejection(
                        RejectionKind::Other,
                        "No settled cohort is ready for delivery.".into(),
                    ),
                )
                .await;
            }
            Err(failure) => {
                self.reject(Some(parent), request, failure).await;
            }
        }
    }

    async fn deliver(
        &mut self,
        parent: &ThreadId,
        manual: bool,
    ) -> Result<Option<WakeId>, Rejection> {
        self.reconcile_finished_children(parent)
            .await
            .map_err(rejection)?;
        let mut ledger = self.ledger(parent);
        let Some(cohort) = ready_cohort(&ledger, manual) else {
            if !manual {
                let entries = record_blocked_wakes(&mut ledger);
                if !entries.is_empty() {
                    self.save_ledger(parent, ledger, entries)
                        .await
                        .map_err(rejection)?;
                }
            }
            return Ok(None);
        };
        let record = self.store.thread(parent).await?;
        if record.projection.has_live_turn() || record.projection.archived {
            #[cfg(test)]
            if record.projection.archived && !manual {
                tests::skipped_archive(parent);
            }
            return Ok(None);
        }
        if !manual && self.defer_automatic_wake(parent).await? {
            return Ok(None);
        }
        let id = WakeId(uuid::Uuid::new_v4().to_string());
        let (wake, text) = result_wake(&ledger, cohort, id);
        self.claim_wake(parent, ledger, wake, text, manual).await
    }

    async fn claim_wake(
        &mut self,
        parent: &ThreadId,
        mut ledger: DelegationLedger,
        mut wake: DelegationWake,
        text: String,
        manual: bool,
    ) -> Result<Option<WakeId>, Rejection> {
        let source = EngineMessageSource::DelegationResults {
            wake: wake.id.clone(),
            delegations: wake.delegations.clone(),
        };
        let prompt = Prompt {
            text: text.clone(),
            origin: Some(source.clone()),
        };
        let events = vec![
            ThreadEvent::EngineMessage { text, source },
            ThreadEvent::DelegationWakeChanged(wake.clone()),
        ];
        let mut claimed = ledger.clone();
        claimed.wakes.push(wake.clone());
        let cohort = cohort_mut(&mut claimed, wake.cohort);
        if manual {
            cohort.manual_delivery = false;
            cohort.manual_reason = None;
        } else {
            cohort.automatic_wakes += 1;
        }
        let (ack, saved) = oneshot::channel();
        let journal = Journal {
            events,
            write: write(claimed.clone()),
            authority: None,
            approval: None,
            ack,
        };
        let dispatch = self
            .dispatch_thread(
                parent,
                ThreadAction::Wake(Box::new(WakeOrder { prompt, journal })).into(),
            )
            .await;
        match dispatch {
            Err(Rejection(
                RejectionKind::HarnessNotReady
                | RejectionKind::WorkingFolderUnusable
                | RejectionKind::WorkingFolderRequired,
                _,
            )) if !manual => {
                wake.state = WakeState::Deferred;
                wake.deferral = Some(WakeDeferral::HarnessUnavailable);
                let cohort = cohort_mut(&mut ledger, wake.cohort);
                cohort.manual_delivery = true;
                cohort.manual_reason = wake.deferral;
                ledger.wakes.push(wake.clone());
                self.save_ledger(
                    parent,
                    ledger,
                    vec![ThreadEvent::DelegationWakeChanged(wake)],
                )
                .await
                .map_err(rejection)?;
                return Ok(None);
            }
            Err(failure) => return Err(failure),
            Ok(()) => {}
        }
        match saved.await {
            Ok(Ok(turn)) => {
                if let Some(saved) = claimed.wakes.last_mut() {
                    saved.turn = turn;
                }
                self.delegation.roots.insert(parent.clone(), claimed);
                Ok(Some(wake.id))
            }
            Ok(Err(failure)) if failure.code == Code::StorageUnavailable => Err(rejection(
                self.delegation_write_failed(parent, &failure.message),
            )),
            Ok(Err(failure)) if failure.code == Code::PermissionCeiling => {
                wake.state = WakeState::Failed;
                wake.failure = Some(WakeFailure::PermissionMode);
                let cohort = cohort_mut(&mut ledger, wake.cohort);
                cohort.manual_delivery = true;
                cohort.manual_reason = None;
                ledger.wakes.push(wake.clone());
                self.save_ledger(
                    parent,
                    ledger,
                    vec![ThreadEvent::DelegationWakeChanged(wake)],
                )
                .await
                .map_err(rejection)?;
                if manual {
                    Err(rejection(failure))
                } else {
                    Ok(None)
                }
            }
            Ok(Err(failure)) if failure.code != Code::NoActiveTurn => Err(rejection(failure)),
            Ok(Err(_)) | Err(_) => Ok(None),
        }
    }

    pub(super) async fn record_wake_attempt(
        &mut self,
        origin: Origin,
        id: WakeId,
        state: WakeState,
    ) -> bool {
        let mut ledger = self.ledger(&origin.thread);
        let Some(wake) = ledger
            .wakes
            .iter_mut()
            .find(|wake| wake.id == id && wake.turn == Some(origin.turn) && wake.state.in_flight())
        else {
            return false;
        };
        if wake.state == state {
            return true;
        }
        wake.state = state;
        let event = ThreadEvent::DelegationWakeChanged(wake.clone());
        self.save_ledger(&origin.thread, ledger, vec![event])
            .await
            .is_ok()
    }

    pub(super) async fn wake_accepted(&mut self, origin: Origin, id: WakeId) {
        let mut ledger = self.ledger(&origin.thread);
        let Some(wake) = ledger.wakes.iter_mut().find(|wake| {
            wake.id == id && wake.turn == Some(origin.turn) && wake.state == WakeState::Dispatched
        }) else {
            return;
        };
        wake.state = WakeState::Delivered;
        let wake = wake.clone();
        for item in ledger
            .requests
            .iter_mut()
            .filter_map(|receipt| receipt.assignment.as_mut())
        {
            if wake.delegations.contains(&item.status.id) {
                item.reported = true;
            }
        }
        if let Err(failure) = self
            .save_ledger(
                &origin.thread,
                ledger,
                vec![ThreadEvent::DelegationWakeChanged(wake)],
            )
            .await
        {
            log::warn!(
                "thread {}: wake delivery could not be recorded: {}",
                origin.thread,
                failure.message
            );
        }
    }

    pub(super) fn wake_receipt_candidates(&self, thread: &ThreadId) -> Vec<WakeId> {
        const MOST_RECENT: usize = 16;
        let Some(ledger) = self.delegation.roots.get(thread) else {
            return Vec::new();
        };
        ledger
            .wakes
            .iter()
            .rev()
            .filter(|wake| {
                wake.state == WakeState::Unconfirmed
                    && assignments(ledger)
                        .any(|item| !item.reported && wake.delegations.contains(&item.status.id))
            })
            .take(MOST_RECENT)
            .map(|wake| wake.id.clone())
            .collect()
    }

    pub(super) async fn confirm_wake_receipts(&mut self, parent: &ThreadId, ids: &[WakeId]) {
        let mut ledger = self.ledger(parent);
        let mut confirmed = Vec::new();
        for wake in &mut ledger.wakes {
            if wake.state == WakeState::Unconfirmed && ids.contains(&wake.id) {
                wake.state = WakeState::Delivered;
                wake.failure = None;
                wake.deferral = None;
                confirmed.push(wake.clone());
            }
        }
        if confirmed.is_empty() {
            return;
        }
        for item in ledger
            .requests
            .iter_mut()
            .filter_map(|receipt| receipt.assignment.as_mut())
        {
            if confirmed
                .iter()
                .any(|wake| wake.delegations.contains(&item.status.id))
            {
                item.reported = true;
            }
        }
        let events = confirmed
            .into_iter()
            .map(ThreadEvent::DelegationWakeChanged)
            .collect();
        let _ = self.save_ledger(parent, ledger, events).await;
    }

    pub(super) async fn end_wake(
        &mut self,
        parent: &ThreadId,
        turn: TurnId,
        outcome: DelegationOutcome,
    ) {
        let mut ledger = self.ledger(parent);
        let Some(wake) = ledger
            .wakes
            .iter_mut()
            .find(|wake| wake.turn == Some(turn) && wake.state.in_flight())
        else {
            return;
        };
        let may_have_reached = wake.state == WakeState::Dispatched;
        match outcome {
            DelegationOutcome::Cancelled | DelegationOutcome::Interrupted => {
                wake.state = WakeState::Deferred;
                wake.deferral = Some(if outcome == DelegationOutcome::Cancelled {
                    WakeDeferral::Stop
                } else {
                    WakeDeferral::Restart
                });
            }
            _ => {
                wake.state = WakeState::Failed;
                wake.failure = Some(if outcome == DelegationOutcome::Failed {
                    WakeFailure::DriverFailed
                } else {
                    WakeFailure::MissingAcknowledgement
                });
            }
        }
        if may_have_reached {
            wake.state = WakeState::Unconfirmed;
        }
        let wake = wake.clone();
        let cohort = cohort_mut(&mut ledger, wake.cohort);
        cohort.manual_delivery = true;
        cohort.manual_reason = wake.deferral;
        if let Err(failure) = self
            .save_ledger(
                parent,
                ledger,
                vec![ThreadEvent::DelegationWakeChanged(wake)],
            )
            .await
        {
            log::warn!(
                "thread {parent}: wake deferral could not be recorded: {}",
                failure.message
            );
        }
    }
}

pub(super) fn record_blocked_wakes(ledger: &mut DelegationLedger) -> Vec<ThreadEvent> {
    let deferred: Vec<_> = blocked_cohorts(ledger)
        .filter_map(|(cohort, reason)| {
            let (mut wake, _) =
                result_wake(ledger, cohort, WakeId(uuid::Uuid::new_v4().to_string()));
            if ledger.wakes.iter().any(|prior| {
                prior.cohort == cohort
                    && prior.state.held()
                    && prior.delegations == wake.delegations
            }) {
                return None;
            }
            wake.state = WakeState::Deferred;
            wake.deferral = Some(reason);
            Some(wake)
        })
        .collect();
    let events = deferred
        .iter()
        .cloned()
        .map(ThreadEvent::DelegationWakeChanged)
        .collect();
    ledger.wakes.extend(deferred);
    events
}

fn result_wake(ledger: &DelegationLedger, cohort: TurnId, id: WakeId) -> (DelegationWake, String) {
    let results: Vec<_> = assignments(ledger)
        .filter_map(|item| match &item.status.state {
            DelegationState::Settled { result }
                if !item.reported && item.request.cohort == cohort =>
            {
                Some((&item.status, result))
            }
            _ => None,
        })
        .collect();
    let text = wake_text(&results);
    let delegations = results
        .iter()
        .map(|(status, _)| status.id.clone())
        .collect();
    (
        DelegationWake {
            id,
            turn: None,
            cohort,
            delegations,
            state: WakeState::Claimed,
            deferral: None,
            failure: None,
        },
        text,
    )
}
