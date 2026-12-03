//! Reconciles ledger records against the exact turns in the saved child logs.

use avcode_events::{
    DelegationError, DelegationErrorCode as Code, DelegationResult, DelegationState, StopReason,
    ThreadEvent, ThreadId, TurnId, WakeDeferral, WakeState,
};
use avcode_storage::{AssignmentResult, DelegationLedger, SavedDelegationLedger};

use crate::delegation::channel::Origin;
use crate::delegation::policy::{assignments, error, is_running};
use crate::delegation::result::{AnswerExcerpt, ReplayExcerpt};

use super::control::settle_assignment;
use super::launch::reject_receipt;
use super::wake::record_blocked_wakes;
use super::{EngineTask, write};

#[cfg(test)]
mod tests;

impl EngineTask {
    pub(in crate::engine_task) async fn recover_delegations(&mut self) {
        let ledgers = match self.store.delegation_ledgers().await {
            Ok(ledgers) => ledgers,
            Err(failure) => {
                log::error!("could not load delegations: {failure}");
                return;
            }
        };
        self.delegation.ledger_available = true;
        let mut parents = Vec::new();
        for (parent, ledger) in ledgers {
            match ledger {
                SavedDelegationLedger::Available(ledger) => {
                    parents.push((parent.clone(), false));
                    self.delegation.roots.insert(parent, ledger);
                }
                SavedDelegationLedger::Legacy(ledger) => {
                    parents.push((parent.clone(), true));
                    self.delegation.roots.insert(parent, ledger);
                }
                SavedDelegationLedger::NewerVersion(version) => {
                    log::warn!(
                        "thread {parent}: delegation ledger uses newer schema version {version}"
                    );
                    self.delegation.unavailable_roots.insert(parent);
                }
                SavedDelegationLedger::Unreadable => {
                    log::error!("thread {parent}: could not decode the delegation ledger");
                    self.delegation.unavailable_roots.insert(parent);
                }
            }
        }
        for (parent, legacy) in parents {
            self.recover_parent(&parent, legacy).await;
        }
    }

    async fn recover_parent(&mut self, parent: &ThreadId, legacy: bool) {
        let mut ledger = self.ledger(parent);
        let mut changed = legacy;
        let mut events = Vec::new();
        for cohort in &mut ledger.cohorts {
            changed |= !cohort.manual_delivery || cohort.manual_reason.is_none();
            cohort.manual_delivery = true;
            cohort.manual_reason.get_or_insert(WakeDeferral::Restart);
        }
        for wake in &mut ledger.wakes {
            if wake.state.in_flight() {
                wake.state = if wake.state == WakeState::Dispatched {
                    WakeState::Unconfirmed
                } else {
                    WakeState::Deferred
                };
                wake.deferral = Some(WakeDeferral::Restart);
                events.push(ThreadEvent::DelegationWakeChanged(wake.clone()));
            } else if legacy && wake.turn.is_some() && wake.state.held() {
                // Version 1 dropped the dispatch fact when deferring or failing an attempt.
                wake.state = WakeState::Unconfirmed;
                events.push(ThreadEvent::DelegationWakeChanged(wake.clone()));
            }
        }
        match self.recover_assignments(parent, &mut ledger).await {
            Ok((assignment_events, reconciled_refusal)) => {
                changed |= reconciled_refusal;
                events.extend(assignment_events);
            }
            Err(failure) => {
                log::warn!(
                    "thread {parent}: could not recover assignments: {}",
                    failure.message
                );
                self.delegation.unavailable_roots.insert(parent.clone());
                return;
            }
        }
        events.extend(record_blocked_wakes(&mut ledger));
        if changed || !events.is_empty() {
            match self
                .store
                .recover_delegation(parent.clone(), events, write(ledger.clone()))
                .await
            {
                Ok(()) => {
                    self.delegation.roots.insert(parent.clone(), ledger);
                }
                Err(failure) => {
                    self.delegation_write_failed(parent, failure);
                }
            }
        }
    }

    async fn recover_assignments(
        &self,
        parent: &ThreadId,
        ledger: &mut DelegationLedger,
    ) -> Result<(Vec<ThreadEvent>, bool), DelegationError> {
        let reconciled_refusal = self.recover_logged_refusals(parent, ledger).await?;
        let mut events = Vec::new();
        for receipt in &mut ledger.requests {
            let Some(item) = &mut receipt.assignment else {
                continue;
            };
            if item.status.state == DelegationState::AwaitingPermission && receipt.reply.is_none() {
                if let Some(rejected) = reject_receipt(receipt, error(Code::NoActiveTurn)) {
                    events.extend(rejected);
                }
            } else if is_running(&item.status.state) {
                let (child, turn) = item
                    .status
                    .child
                    .as_ref()
                    .zip(item.child_turn)
                    .ok_or_else(|| error(Code::StorageUnavailable))?;
                let result = self.saved_child_end(child, turn).await?.unwrap_or_else(|| {
                    AnswerExcerpt::default().finish(StopReason::Interrupted, None)
                });
                events.push(settle_assignment(item, result));
            }
        }
        Ok((events, reconciled_refusal))
    }

    pub(super) async fn reconcile_finished_children(
        &mut self,
        parent: &ThreadId,
    ) -> Result<(), DelegationError> {
        self.ensure_root_delegation_storage(parent)?;
        let ledger = self.ledger(parent);
        for (child, turn) in assignments(&ledger)
            .filter(|item| is_running(&item.status.state))
            .filter_map(|item| item.status.child.as_ref().zip(item.child_turn))
        {
            if let Some(result) = self.saved_child_end(child, turn).await? {
                self.settle_child(parent, child, turn, result).await?;
            }
        }
        Ok(())
    }

    pub(super) async fn saved_child_end(
        &self,
        child: &ThreadId,
        turn: TurnId,
    ) -> Result<Option<DelegationResult>, DelegationError> {
        let record = match self.store.thread(child).await {
            Ok(record) => record,
            Err(failure) if failure.kind == avcode_events::RejectionKind::ThreadNotFound => {
                return Ok(None);
            }
            Err(_) => return Err(error(Code::StorageUnavailable)),
        };
        if record.projection.turn_started_seq == Some(turn.0) {
            return Ok(None);
        }
        if let Some(result) = self
            .store
            .assignment_result(child, turn.0)
            .await
            .map_err(|_| error(Code::StorageUnavailable))?
        {
            return Ok(Some(result));
        }
        self.replay_assignment(child, turn).await
    }

    async fn replay_assignment(
        &self,
        child: &ThreadId,
        turn: TurnId,
    ) -> Result<Option<DelegationResult>, DelegationError> {
        let mut after = turn.0;
        let mut answer = ReplayExcerpt::open().map_err(|_| error(Code::StorageUnavailable))?;
        loop {
            let page = self
                .store
                .control_page(child, after)
                .await
                .map_err(|_| error(Code::StorageUnavailable))?;
            if page.entries.is_empty() {
                return Ok(None);
            }
            for entry in page.entries {
                after = entry.seq;
                match entry.event {
                    ThreadEvent::TurnEnd { reason, detail, .. } => {
                        let reason = if reason.is_interrupted(detail.as_deref()) {
                            StopReason::Interrupted
                        } else {
                            reason
                        };
                        let result = answer
                            .finish(reason, entry.seq)
                            .map_err(|_| error(Code::StorageUnavailable))?;
                        self.store
                            .remember_assignment_result(
                                child,
                                AssignmentResult {
                                    opening: turn.0,
                                    result: result.clone(),
                                },
                            )
                            .await
                            .map_err(|_| error(Code::StorageUnavailable))?;
                        return Ok(Some(result));
                    }
                    event if event.opens_turn() => return Ok(None),
                    event => answer
                        .observe(&event)
                        .map_err(|_| error(Code::StorageUnavailable))?,
                }
            }
        }
    }

    pub(super) async fn delegation_ended(&mut self, origin: Origin, result: DelegationResult) {
        let Origin { thread, turn } = origin;
        let outcome = result.outcome;
        self.delegation
            .unavailable_refusals
            .retain(|(saved, opening, _)| saved != &thread || *opening != turn);
        if self
            .delegation
            .active
            .get(&thread)
            .is_some_and(|active| active.turn == turn)
        {
            self.delegation.active.remove(&thread);
            self.tool_server_turn(&thread, None);
        }
        if let Some(root) = self.child_owner(&thread, turn)
            && let Err(failure) = self.settle_child(&root, &thread, turn, result).await
        {
            log::warn!(
                "thread {thread}: could not settle a delegation: {}",
                failure.message
            );
        }
        if self.delegation.roots.contains_key(&thread) {
            self.close_launches(&thread, turn).await;
            self.end_wake(&thread, turn, outcome).await;
            self.delegation.ready.insert(thread);
        }
    }

    async fn close_launches(&mut self, parent: &ThreadId, turn: TurnId) {
        let ledger = self.ledger(parent);
        for item in assignments(&ledger).filter(|item| {
            item.request.turn == turn && item.status.state == DelegationState::AwaitingPermission
        }) {
            let id = &item.status.id;
            let failure = error(Code::NoActiveTurn);
            let result = self
                .reject_pending(parent, id, failure.clone())
                .await
                .and(Err(failure));
            self.delegation.resolve(id, &result);
        }
    }
}
