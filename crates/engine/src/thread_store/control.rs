//! Keyed reads for an owning thread task.

use avcode_events::{Seq, ThreadId};
use avcode_storage::{ControlSummary, NativeOwner};
use tokio::sync::oneshot;

use crate::thread_log::LogError;

use super::backend::Tables;
use super::writer::retry_locked;
use super::{ThreadStore, Work};

pub(crate) enum PreparationProgress {
    Ready,
    More,
    Locked,
    Yielded,
}

impl ThreadStore {
    /// Reads control facts for a recorder after the engine has prepared the thread.
    pub(crate) async fn prepare_control(&self, id: &ThreadId) -> Result<ControlSummary, LogError> {
        self.control_if_ready(id)
            .await?
            .ok_or_else(|| LogError::new("the thread's control facts are still preparing"))
    }

    pub(crate) async fn control_if_ready(
        &self,
        id: &ThreadId,
    ) -> Result<Option<ControlSummary>, LogError> {
        let id = id.clone();
        self.ask(move |backend| match &mut backend.tables {
            Tables::Disk(store) => Ok(retry_locked(|| store.control_summary(&id))?),
            Tables::Memory(memory) => {
                let thread = memory.get_mut(&id)?;
                thread.sync_control()?;
                Ok(Some(thread.control.summary.clone()))
            }
        })
        .await
    }

    pub(crate) async fn prepare_slice(
        &self,
        id: &ThreadId,
    ) -> Result<PreparationProgress, LogError> {
        let id = id.clone();
        let (ack, reply) = oneshot::channel();
        let result = self
            .send(Work::Preparation { thread: id, ack }, reply)
            .await;
        #[cfg(test)]
        if matches!(result, Ok(PreparationProgress::More))
            && let Some(pause) = self
                .database_path
                .as_deref()
                .and_then(avcode_storage::read_counts::CountSlices::pause_after_slice)
        {
            tokio::time::sleep(pause).await;
        }
        result
    }

    pub(crate) async fn last_seq(&self, id: &ThreadId) -> Result<Option<Seq>, LogError> {
        let id = id.clone();
        self.ask(move |backend| match &backend.tables {
            Tables::Disk(store) => Ok(retry_locked(|| store.last_seq(&id))?),
            Tables::Memory(memory) => Ok(memory.get(&id)?.log.last_seq()),
        })
        .await
    }

    pub(crate) async fn repair_memory(
        &self,
        id: &ThreadId,
    ) -> Result<Vec<avcode_events::ThreadEvent>, LogError> {
        let id = id.clone();
        self.ask(move |backend| match &backend.tables {
            Tables::Memory(memory) => Ok(memory.get(&id)?.recovery.repair()),
            Tables::Disk(_) => Ok(Vec::new()),
        })
        .await
    }

    pub(crate) async fn has_grant(
        &self,
        id: &ThreadId,
        grant: &str,
        opened_through: Option<Seq>,
    ) -> Result<bool, LogError> {
        let id = id.clone();
        let grant = grant.to_owned();
        self.ask(move |backend| match &backend.tables {
            Tables::Disk(store) => Ok(retry_locked(|| {
                store.thread_grant_at(&id, &grant, opened_through)
            })?),
            Tables::Memory(memory) => Ok(memory.get(&id)?.control.grant_at(&grant, opened_through)),
        })
        .await
    }

    pub(crate) async fn native_owners(
        &self,
        thread: &ThreadId,
        scope: Option<Seq>,
        ids: Vec<String>,
    ) -> Result<Vec<(String, NativeOwner)>, LogError> {
        let thread = thread.clone();
        self.ask(move |backend| {
            ids.into_iter()
                .map(|id| {
                    let owner = match &backend.tables {
                        Tables::Disk(store) => {
                            retry_locked(|| store.native_owner(&thread, scope, &id))?
                        }
                        Tables::Memory(memory) => memory.get(&thread)?.control.owner(scope, &id),
                    };
                    Ok((id, owner))
                })
                .collect()
        })
        .await
    }
}

impl ThreadStore {
    pub(crate) async fn assignment_result(
        &self,
        child: &ThreadId,
        start: Seq,
    ) -> Result<Option<avcode_events::DelegationResult>, LogError> {
        let id = child.clone();
        self.ask(move |backend| match &backend.tables {
            Tables::Disk(store) => Ok(retry_locked(|| store.assignment_result(&id, start))?),
            Tables::Memory(memory) => Ok(memory.get(&id)?.control.assignments.get(&start).cloned()),
        })
        .await
    }

    pub(crate) async fn remember_assignment_result(
        &self,
        child: &ThreadId,
        result: avcode_storage::AssignmentResult,
    ) -> Result<(), LogError> {
        let id = child.clone();
        self.ask(move |backend| match &mut backend.tables {
            Tables::Disk(store) => Ok(retry_locked(|| {
                store.remember_assignment_result(&id, &result)
            })?),
            Tables::Memory(_) => backend.remember_memory_assignment(&id, result),
        })
        .await
    }

    pub(crate) async fn delegation_refusal(
        &self,
        parent: &ThreadId,
        delegation: &avcode_events::DelegationId,
        after: Seq,
    ) -> Result<Option<avcode_events::DelegationError>, LogError> {
        let id = parent.clone();
        let delegation = delegation.clone();
        let lookup = self
            .ask({
                let id = id.clone();
                let delegation = delegation.clone();
                move |backend| match &backend.tables {
                    Tables::Disk(store) if store.control_summary(&id)?.is_none() => Ok(None),
                    Tables::Disk(store) => Ok(Some(retry_locked(|| {
                        store.delegation_refusal(&id, &delegation, after)
                    })?)),
                    Tables::Memory(memory) => {
                        Ok(Some(memory.get(&id)?.control.refusal(&delegation, after)))
                    }
                }
            })
            .await?;
        if let Some(found) = lookup {
            return Ok(found);
        }
        // Startup can reconcile an old receipt without preparing its whole
        // thread. Only the suffix after the outstanding request matters.
        let mut cursor = after;
        let mut found = None;
        loop {
            let page = self.control_page(&id, cursor).await?;
            if page.entries.is_empty() {
                return Ok(found);
            }
            for entry in page.entries {
                cursor = entry.seq;
                if let avcode_events::ThreadEvent::DelegationChanged {
                    delegation: saved,
                    state: avcode_events::DelegationState::Rejected { error },
                } = entry.event
                    && saved == delegation
                {
                    found = Some(error);
                }
            }
        }
    }

    pub(crate) async fn control_page(
        &self,
        thread: &ThreadId,
        after: Seq,
    ) -> Result<avcode_events::ThreadLogPage, LogError> {
        let thread = thread.clone();
        self.ask(move |backend| {
            backend.read_page(
                &thread,
                Some(after),
                avcode_events::ReplayPage {
                    before: None,
                    forward: true,
                    limit: 128,
                },
            )
        })
        .await
    }
}

impl super::backend::Backend {
    pub(super) fn remember_memory_assignment(
        &mut self,
        thread: &ThreadId,
        result: avcode_storage::AssignmentResult,
    ) -> Result<(), LogError> {
        let Tables::Memory(memory) = &mut self.tables else {
            return Err(LogError::new("expected an in-memory thread"));
        };
        memory
            .get_mut(thread)?
            .control
            .assignments
            .entry(result.opening)
            .or_insert(result.result);
        Ok(())
    }
}
