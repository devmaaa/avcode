//! Records refusals even when a thread's delegation ledger is unavailable.

use avcode_events::{
    DelegationError, DelegationId, DelegationRefusal as Refusal, DelegationState,
    PermissionResolver, ThreadEvent, ThreadId,
};
use avcode_storage::{DelegationLedger, DelegationReceipt};
use tokio::sync::oneshot;

use crate::delegation::channel::Origin;
use crate::delegation::policy::error;
use crate::thread_log::recording::ThreadLogRecorder;
use crate::thread_task::ThreadAction;

use super::{EngineTask, launch::reject_receipt};

impl EngineTask {
    pub(super) fn launch_refusal(id: DelegationId, error: DelegationError) -> ThreadEvent {
        ThreadEvent::DelegationChanged {
            delegation: id,
            state: DelegationState::Rejected { error },
        }
    }

    pub(super) async fn record_refusal_without_ledger(
        &mut self,
        origin: &Origin,
        client_request_id: &str,
        failure: &DelegationError,
    ) {
        if !matches!(
            failure.refusal,
            Some(Refusal::Depth | Refusal::StorageUnavailable)
        ) || !self.delegation.unavailable_refusals.insert((
            origin.thread.clone(),
            origin.turn,
            client_request_id.to_owned(),
        )) {
            return;
        }
        let id = DelegationId(uuid::Uuid::new_v4().to_string());
        self.record_refusal(&origin.thread, Self::launch_refusal(id, failure.clone()))
            .await;
    }

    pub(in crate::engine_task) async fn record_refusal(
        &self,
        thread: &ThreadId,
        event: ThreadEvent,
    ) {
        if let Some(Some(inbox)) = self.threads.get(thread) {
            let (done, saved) = oneshot::channel();
            if inbox
                .send(ThreadAction::RecordRefusal(Box::new((event.clone(), done))).into())
                .is_ok()
                && saved.await.is_ok()
            {
                return;
            }
        }
        let Ok(record) = self.store.thread(thread).await else {
            return;
        };
        if let Ok((mut log, _, _)) =
            ThreadLogRecorder::open(&record, self.store.clone(), self.events.clone()).await
            && let Err(error) = log.record(event).await
        {
            log.save_failed(&error).await;
        }
    }

    pub(super) async fn person_or_mode_refusal(
        &self,
        parent: &ThreadId,
        receipt: &DelegationReceipt,
    ) -> Refusal {
        let Some(assignment) = &receipt.assignment else {
            return Refusal::PermissionCeiling;
        };
        let Ok(entries) = self.store.read_after(parent, Some(receipt.turn.0)).await else {
            return Refusal::PermissionCeiling;
        };
        let id = entries.iter().rev().find_map(|entry| match &entry.event {
            ThreadEvent::PermissionRequest { id, tool_call, .. }
                if *tool_call == assignment.request.tool_call =>
            {
                Some(id)
            }
            _ => None,
        });
        if entries.iter().any(|entry| {
            matches!(&entry.event,
            ThreadEvent::PermissionResolved { id: resolved, by: PermissionResolver::Mode, .. }
                if id == Some(resolved))
        }) {
            Refusal::ReadOnly
        } else {
            Refusal::Person
        }
    }

    pub(super) async fn recover_logged_refusals(
        &self,
        parent: &ThreadId,
        ledger: &mut DelegationLedger,
    ) -> Result<bool, DelegationError> {
        let pending = ledger.requests.iter_mut().filter(|receipt| {
            receipt.reply.is_none()
                && receipt.assignment.as_ref().is_some_and(|assignment| {
                    assignment.status.state == DelegationState::AwaitingPermission
                })
        });
        let mut pending: Vec<_> = pending.collect();
        let Some(first) = pending.iter().map(|receipt| receipt.turn.0).min() else {
            return Ok(false);
        };
        let entries = self
            .store
            .read_after(parent, Some(first))
            .await
            .map_err(|_| error(avcode_events::DelegationErrorCode::StorageUnavailable))?;
        let refusals: std::collections::HashMap<_, _> = entries
            .into_iter()
            .filter_map(|entry| match entry.event {
                ThreadEvent::DelegationChanged {
                    delegation,
                    state: DelegationState::Rejected { error },
                } => Some((delegation, error)),
                _ => None,
            })
            .collect();
        let mut changed = false;
        for receipt in &mut pending {
            if let Some(failure) = receipt
                .assignment
                .as_ref()
                .and_then(|item| refusals.get(&item.status.id))
            {
                changed |= reject_receipt(receipt, failure.clone()).is_some();
            }
        }
        Ok(changed)
    }
}
