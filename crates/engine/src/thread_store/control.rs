//! Keyed reads for an owning thread task.

use avcode_events::{Seq, ThreadId};
use avcode_storage::{ControlSummary, NativeOwner};

use crate::thread_log::LogError;

use super::ThreadStore;
use super::backend::Tables;
use super::writer::retry_locked;

impl ThreadStore {
    pub(crate) async fn prepare_control(&self, id: &ThreadId) -> Result<ControlSummary, LogError> {
        let id = id.clone();
        self.ask(move |backend| match &mut backend.tables {
            Tables::Disk(store) => Ok(retry_locked(|| store.prepare_control(&id))?),
            Tables::Memory(memory) => {
                let thread = memory.get_mut(&id)?;
                thread.sync_control()?;
                Ok(thread.control.summary.clone())
            }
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
        self.ask(move |backend| match &mut backend.tables {
            Tables::Disk(store) => {
                retry_locked(|| store.prepare_control(&id))?;
                Ok(retry_locked(|| {
                    store.delegation_refusal(&id, &delegation, after)
                })?)
            }
            Tables::Memory(memory) => Ok(memory.get(&id)?.control.refusal(&delegation, after)),
        })
        .await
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
