//! Records refusals even when a thread's delegation ledger is unavailable.

use avcode_events::{
    DelegationError, DelegationErrorCode as Code, DelegationId, DelegationRefusal as Refusal,
    DelegationState, PermissionResolver, ThreadEvent, ThreadId, ThreadLogEntry, ToolCallId,
};
use avcode_storage::{DelegationLedger, DelegationReceipt};
use tokio::sync::oneshot;

use crate::delegation::channel::Origin;
use crate::delegation::policy::{error, refused};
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

    /// The error for a launch whose permission request was refused: by the
    /// person, by the permission mode, or by the waiting limit.
    pub(super) async fn permission_refusal(
        &self,
        parent: &ThreadId,
        receipt: &DelegationReceipt,
    ) -> DelegationError {
        let cause = match &receipt.assignment {
            Some(assignment) => match self.store.read_after(parent, Some(receipt.turn.0)).await {
                Ok(entries) => refusal_cause(&entries, &assignment.request.tool_call),
                Err(_) => Refusal::PermissionCeiling,
            },
            None => Refusal::PermissionCeiling,
        };
        refusal_error(cause)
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

/// Why a launch's permission request was refused, from the parent's log
/// since its turn opened: declined at the waiting limit (it never waited),
/// refused by the permission mode, or else by the person.
pub(super) fn refusal_cause(entries: &[ThreadLogEntry], tool_call: &ToolCallId) -> Refusal {
    let mut asked = None;
    for entry in entries.iter().rev() {
        match &entry.event {
            ThreadEvent::PermissionDeclinedAtLimit {
                tool_call: declined,
                ..
            } if declined == tool_call => return Refusal::WaitingLimit,
            ThreadEvent::PermissionRequest {
                id,
                tool_call: for_call,
                ..
            } if for_call == tool_call => {
                asked = Some(id);
                break;
            }
            _ => {}
        }
    }
    let by_mode = entries.iter().any(|entry| {
        matches!(&entry.event,
            ThreadEvent::PermissionResolved { id, by: PermissionResolver::Mode, .. }
                if asked == Some(id))
    });
    if by_mode {
        Refusal::ReadOnly
    } else {
        Refusal::Person
    }
}

/// The error the parent's model gets: the waiting limit is capacity, so the
/// model may retry once a request is answered, and it is never the
/// person's refusal that holds for the rest of the turn.
pub(super) fn refusal_error(cause: Refusal) -> DelegationError {
    let code = match cause {
        Refusal::Person => Code::PersonRefused,
        Refusal::WaitingLimit => Code::LimitReached,
        _ => Code::PermissionCeiling,
    };
    refused(code, cause)
}

#[cfg(test)]
mod tests;
