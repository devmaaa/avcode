//! Cancels one assignment or records a stop before interrupting a subtree.

use avcode_events::{
    DelegationError, DelegationErrorCode as Code, DelegationId, DelegationResult, DelegationState,
    DelegationStatus, EngineEvent, RejectionKind, RequestId, ThreadEvent, ThreadId, ToolStatus,
    TurnId, WakeDeferral,
};
use avcode_storage::{DelegationAssignment, DelegationLedger};
use tokio::sync::oneshot;

use crate::delegation::channel::SubtreeBarrier;
use crate::delegation::policy::{assignments, error, is_running};
use crate::engine_task::Rejection;
use crate::thread_task::ThreadAction;

use super::EngineTask;
use super::launch::{state_change, tool_finished};

impl EngineTask {
    pub(in crate::engine_task) async fn cancel_delegation_command(
        &mut self,
        parent: ThreadId,
        id: DelegationId,
        request: Option<RequestId>,
    ) {
        match self.cancel_assignment(&parent, &id).await {
            Ok(delegation) => {
                self.publish(EngineEvent::DelegationCancelled {
                    parent,
                    delegation,
                    request,
                })
                .await;
            }
            Err(failure) => self.reject(Some(parent), request, rejection(failure)).await,
        }
    }

    pub(in crate::engine_task) async fn cancel_assignment(
        &mut self,
        parent: &ThreadId,
        id: &DelegationId,
    ) -> Result<DelegationStatus, DelegationError> {
        self.ensure_root_delegation_storage(parent)?;
        let mut ledger = self.ledger(parent);
        let receipt = ledger
            .requests
            .iter_mut()
            .find(|receipt| {
                receipt
                    .assignment
                    .as_ref()
                    .is_some_and(|item| &item.status.id == id)
            })
            .ok_or_else(|| error(Code::NotFound))?;
        let item = receipt
            .assignment
            .as_mut()
            .ok_or_else(|| error(Code::NotFound))?;
        match item.status.state {
            DelegationState::AwaitingPermission => {
                let failure = error(Code::PermissionCeiling);
                item.status.state = DelegationState::Rejected {
                    error: failure.clone(),
                };
                receipt.reply = Some(Err(failure));
                let events = vec![state_change(item), tool_finished(item, ToolStatus::Failed)];
                let snapshot = item.status.clone();
                self.save_ledger(parent, ledger, events).await?;
                self.route(
                    parent.clone(),
                    ThreadAction::WithdrawDelegation(id.0.clone()).into(),
                )
                .await;
                self.delegation
                    .resolve(id, &Err(error(Code::PermissionCeiling)));
                self.delegation.ready.insert(parent.clone());
                Ok(snapshot)
            }
            DelegationState::Running => {
                let child = item
                    .status
                    .child
                    .clone()
                    .zip(item.child_turn)
                    .ok_or_else(|| error(Code::StorageUnavailable))?;
                if let Some(result) = self.saved_child_end(&child.0, child.1).await? {
                    self.settle_child(parent, &child.0, child.1, result).await?;
                    return self.owned_status(parent, id).await;
                }
                item.status.state = DelegationState::Stopping;
                let event = state_change(item);
                let snapshot = item.status.clone();
                self.save_ledger(parent, ledger, vec![event]).await?;
                self.route(child.0, ThreadAction::CancelDelegated(child.1).into())
                    .await;
                Ok(snapshot)
            }
            _ => Ok(item.status.clone()),
        }
    }

    pub(in crate::engine_task) async fn stop_subtree_command(
        &mut self,
        root: ThreadId,
        request: Option<RequestId>,
    ) {
        match self.stop_subtree(&root).await {
            Ok(affected) => {
                self.publish(EngineEvent::SubtreeStopAccepted {
                    root,
                    affected,
                    request,
                })
                .await;
            }
            Err(failure) => self.reject(Some(root), request, failure).await,
        }
    }

    async fn stop_subtree(&mut self, root: &ThreadId) -> Result<Vec<ThreadId>, Rejection> {
        let record = self.store.thread(root).await?;
        let ledger_free_child = record.info.parent.is_some()
            && !self.delegation.roots.contains_key(root)
            && !self.delegation.unavailable_roots.contains(root);
        if !ledger_free_child {
            self.ensure_root_delegation_storage(root)
                .map_err(rejection)?;
        }
        let affected = self.store.subtree(root).await?;
        let releases = self.hold_descendants(root, &affected).await;
        if ledger_free_child {
            self.record_child_subtree_stop(root).await?;
        } else {
            self.stop_delegation_subtree(root)
                .await
                .map_err(rejection)?;
        }
        self.cancel_preparing_subtree(&affected).await;
        for release in releases {
            let _ = release.send(true);
        }
        Ok(affected)
    }

    async fn record_child_subtree_stop(&mut self, root: &ThreadId) -> Result<(), Rejection> {
        let (recorded, saved) = oneshot::channel();
        self.dispatch_thread(root, ThreadAction::RecordSubtreeStop(recorded).into())
            .await?;
        if let Ok(result) = saved.await {
            return result.map_err(Into::into);
        }
        // The thread task retired before it could take the command.
        let (recorded, saved) = oneshot::channel();
        self.open_saved(root, ThreadAction::RecordSubtreeStop(recorded).into())
            .await?;
        saved
            .await
            .map_err(|_| rejection(error(Code::StorageUnavailable)))?
            .map_err(Into::into)
    }

    async fn stop_delegation_subtree(&mut self, root: &ThreadId) -> Result<(), DelegationError> {
        if let Err(failure) = self.reconcile_finished_children(root).await {
            log::warn!(
                "thread {root}: could not reconcile completed assignments before stopping: {}",
                failure.message
            );
        }
        let mut ledger = self.ledger(root);
        let mut events = vec![ThreadEvent::SubtreeStopRequested];
        let mut rejected = Vec::new();
        for cohort in &mut ledger.cohorts {
            cohort.manual_delivery = true;
            cohort.manual_reason = Some(WakeDeferral::Stop);
        }
        stop_assignments(&mut ledger, &mut events, &mut rejected);
        self.save_ledger(root, ledger, events).await?;
        self.delegation.ready.remove(root);
        for id in rejected {
            self.delegation
                .resolve(&id, &Err(error(Code::NoActiveTurn)));
        }
        Ok(())
    }

    async fn hold_descendants(
        &self,
        root: &ThreadId,
        affected: &[ThreadId],
    ) -> Vec<oneshot::Sender<bool>> {
        let mut barriers = Vec::new();
        for id in affected.iter().filter(|id| *id != root) {
            let Some(inbox) = self.threads.get(id).and_then(Option::as_ref) else {
                continue;
            };
            let (entered, reached) = oneshot::channel();
            let (release, released) = oneshot::channel();
            let action = ThreadAction::SubtreeBarrier(SubtreeBarrier {
                entered,
                release: released,
            });
            if inbox.send(action.into()).is_ok() {
                barriers.push((reached, release));
            }
        }
        let mut releases = Vec::with_capacity(barriers.len());
        for (reached, release) in barriers {
            if reached.await.is_ok() {
                releases.push(release);
            }
        }
        releases
    }

    pub(in crate::engine_task) async fn stop_parent_turn(
        &mut self,
        parent: &ThreadId,
        stopped: TurnId,
    ) {
        let mut ledger = self.ledger(parent);
        let Some(cohort) = ledger
            .cohorts
            .iter_mut()
            .find(|cohort| cohort.turn == stopped)
        else {
            return;
        };
        cohort.manual_delivery = true;
        cohort.manual_reason = Some(WakeDeferral::Stop);
        let _ = self.save_ledger(parent, ledger, Vec::new()).await;
    }

    pub(super) async fn settle_child(
        &mut self,
        parent: &ThreadId,
        child: &ThreadId,
        turn: TurnId,
        result: DelegationResult,
    ) -> Result<(), DelegationError> {
        let mut ledger = self.ledger(parent);
        let Some(item) = ledger
            .requests
            .iter_mut()
            .filter_map(|receipt| receipt.assignment.as_mut())
            .find(|item| {
                item.status.child.as_ref() == Some(child)
                    && item.child_turn == Some(turn)
                    && is_running(&item.status.state)
            })
        else {
            return Ok(());
        };
        let event = settle_assignment(item, result);
        self.save_ledger(parent, ledger, vec![event]).await?;
        self.delegation.ready.insert(parent.clone());
        Ok(())
    }

    pub(super) fn child_owner(&self, child: &ThreadId, turn: TurnId) -> Option<ThreadId> {
        self.delegation.roots.iter().find_map(|(root, ledger)| {
            assignments(ledger)
                .any(|item| {
                    item.status.child.as_ref() == Some(child)
                        && item.child_turn == Some(turn)
                        && is_running(&item.status.state)
                })
                .then(|| root.clone())
        })
    }
}

pub(super) fn settle_assignment(
    item: &mut DelegationAssignment,
    result: DelegationResult,
) -> ThreadEvent {
    item.status.state = DelegationState::Settled { result };
    state_change(item)
}

fn stop_assignments(
    ledger: &mut DelegationLedger,
    events: &mut Vec<ThreadEvent>,
    rejected: &mut Vec<DelegationId>,
) {
    for receipt in &mut ledger.requests {
        let Some(item) = &mut receipt.assignment else {
            continue;
        };
        match item.status.state {
            DelegationState::AwaitingPermission => {
                let error = error(Code::NoActiveTurn);
                receipt.reply = Some(Err(error.clone()));
                item.status.state = DelegationState::Rejected { error };
                rejected.push(item.status.id.clone());
                events.push(state_change(item));
                events.push(tool_finished(item, ToolStatus::Failed));
            }
            DelegationState::Running => {
                item.status.state = DelegationState::Stopping;
                events.push(state_change(item));
            }
            _ => {}
        }
    }
}

pub(super) fn rejection(failure: DelegationError) -> Rejection {
    let kind = match failure.code {
        Code::StorageUnavailable => RejectionKind::Storage,
        Code::NotFound => RejectionKind::ThreadNotFound,
        Code::NoActiveTurn => RejectionKind::NoTurnRunning,
        Code::PermissionCeiling => RejectionKind::PermissionModeUnsupported,
        _ => RejectionKind::Other,
    };
    Rejection(kind, failure.message)
}
