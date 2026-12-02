//! Lists thread summaries and publishes changes in the writer's commit order.

use std::collections::{HashMap, HashSet};

use avcode_events::{
    EngineEvent, PermissionMode, ThreadActivity, ThreadEvent, ThreadId, ThreadLogEntry,
    ThreadSummary,
};
use avcode_storage::{StorageError, ThreadChange, ThreadRecord, affects_summary};

use crate::thread_log::LogError;
use crate::thread_mode::known;

use super::backend::{Backend, Tables};
use super::writer::retry_locked;

type SummaryChanges = HashMap<ThreadId, ThreadSummary>;

impl Backend {
    pub(super) fn summaries(&self, include_archived: bool) -> Result<Vec<ThreadSummary>, LogError> {
        let records = self.list()?;
        let index: HashMap<_, _> = records
            .iter()
            .map(|record| (&record.info.id, record))
            .collect();
        let mut summaries: Vec<_> = records
            .iter()
            .filter(|record| include_archived || !record.projection.archived)
            .map(|record| {
                let mut summary = self.summary_with_save_status(record);
                summary.permission_mode = capped_mode(record, &index);
                summary
            })
            .collect();
        summaries.sort_unstable_by(|a, b| {
            b.activity_order
                .cmp(&a.activity_order)
                .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
                .then_with(|| a.info.id.cmp(&b.info.id))
        });
        Ok(summaries)
    }

    pub(super) fn before_append<'a>(
        &self,
        entries: impl Iterator<Item = (&'a ThreadId, &'a ThreadLogEntry)>,
    ) -> Option<SummaryChanges> {
        let mut ids = HashSet::new();
        let mut mode_changes = HashSet::new();
        for (id, entry) in entries {
            if matches!(entry.event, ThreadEvent::PermissionModeChanged { .. }) {
                mode_changes.insert(id);
            }
            if affects_summary(&entry.event) {
                ids.insert(id.clone());
            }
        }
        for id in mode_changes {
            // An unopened descendant's effective permission mode can change too.
            match self.subtree(id) {
                Ok(subtree) => ids.extend(subtree),
                Err(error) => log::warn!("could not read thread {id} subtree: {error}"),
            }
        }
        (!ids.is_empty()).then(|| self.before_thread_changes(&ids))
    }

    pub(super) fn before_thread_changes<'a>(
        &self,
        ids: impl IntoIterator<Item = &'a ThreadId>,
    ) -> SummaryChanges {
        match self.summaries_for(ids) {
            Ok(summaries) => summaries
                .into_iter()
                .map(|summary| (summary.info.id.clone(), summary))
                .collect(),
            Err(error) => {
                log::warn!("could not read thread summaries: {error}");
                HashMap::new()
            }
        }
    }

    pub(super) fn publish_changes(&self, changes: Option<SummaryChanges>) {
        let Some(before) = changes else {
            return;
        };
        match self.summaries_for(before.keys()) {
            Ok(summaries) => {
                for summary in summaries {
                    if before.get(&summary.info.id) != Some(&summary) {
                        self.events
                            .publish_from_writer(EngineEvent::ThreadSummaryChanged { summary });
                    }
                }
            }
            Err(error) => log::warn!("could not publish thread summaries: {error}"),
        }
    }

    fn summary_with_save_status(&self, record: &ThreadRecord) -> ThreadSummary {
        let mut summary = record.summary();
        if self.stopped_on_save.contains(&record.info.id) {
            summary.activity = ThreadActivity::Failed;
            summary.pending_permissions.clear();
            summary.pending_questions.clear();
            summary.turn_started_at_ms = None;
            summary.active_step = None;
        }
        summary
    }

    fn summaries_for<'a>(
        &self,
        ids: impl IntoIterator<Item = &'a ThreadId>,
    ) -> Result<Vec<ThreadSummary>, LogError> {
        ids.into_iter().map(|id| self.summary_for(id)).collect()
    }

    fn summary_for(&self, id: &ThreadId) -> Result<ThreadSummary, LogError> {
        let record = self.thread(id)?;
        let mut summary = self.summary_with_save_status(&record);
        let mut visited = HashSet::new();
        let mut mode = known(record.permission_mode);
        let mut parent = record.info.parent;
        while let Some(id) = parent.filter(|id| visited.insert(id.clone())) {
            let record = self.thread(&id)?;
            mode = mode.min(known(record.permission_mode));
            parent = record.info.parent;
        }
        summary.permission_mode = mode;
        Ok(summary)
    }

    pub(super) fn publish_summary(&self, id: &ThreadId) {
        match self.summary_for(id) {
            Ok(summary) => self
                .events
                .publish_from_writer(EngineEvent::ThreadSummaryChanged { summary }),
            Err(error) => log::warn!("could not publish thread {id} summary: {error}"),
        }
    }

    pub(super) fn publish_entries(
        &mut self,
        id: &ThreadId,
        entries: &[ThreadLogEntry],
        live: bool,
    ) {
        self.publish_committed(
            id,
            entries.iter().map(|entry| {
                #[cfg(test)]
                PREVIEW_REBUILDS.with(|count| count.set(count.get() + 1));
                avcode_storage::preview_tool_entry(entry).into_owned()
            }),
            live,
        );
    }

    pub(super) fn publish_committed(
        &mut self,
        id: &ThreadId,
        entries: impl IntoIterator<Item = ThreadLogEntry>,
        live: bool,
    ) {
        for entry in entries {
            if entry.event.opens_turn() {
                self.stopped_on_save.remove(id);
            }
            if live {
                self.events.publish_from_writer(EngineEvent::Thread {
                    thread: id.clone(),
                    entry,
                });
            }
        }
    }

    pub(super) fn save_failed(&mut self, thread: &ThreadId, reason: String) {
        if self
            .thread(thread)
            .is_err_and(|error| error.kind == avcode_events::RejectionKind::ThreadNotFound)
        {
            return;
        }
        let before = self.before_thread_changes([thread]);
        self.stopped_on_save.insert(thread.clone());
        self.events
            .publish_from_writer(EngineEvent::ThreadSaveFailed {
                thread: thread.clone(),
                reason,
            });
        self.publish_changes(Some(before));
    }

    pub(super) fn change(
        &mut self,
        id: &ThreadId,
        change: &ThreadChange,
        time_ms: u64,
    ) -> Result<Vec<ThreadId>, LogError> {
        let ids = if matches!(change, ThreadChange::Archive(_)) {
            self.subtree(id)?
        } else {
            vec![id.clone()]
        };
        let before = self.before_thread_changes(&ids);
        if matches!(change, ThreadChange::Archive(false))
            && let Some(parent) = &self.thread(id)?.info.parent
            && self.thread(parent)?.projection.archived
        {
            return Err(StorageError::ArchivedParent(parent.clone()).into());
        }
        match &mut self.tables {
            Tables::Disk(store) => retry_locked(|| store.change_thread(id, change, time_ms))?,
            Tables::Memory(memory) => {
                for id in &ids {
                    let thread = memory.get_mut(id)?;
                    let title = (
                        thread.record.title.clone(),
                        thread.record.projection.title_is_manual,
                    );
                    change.apply(&mut thread.record, thread.log.last_seq(), time_ms);
                    if title.0 != thread.record.title
                        || title.1 != thread.record.projection.title_is_manual
                    {
                        memory.activity_order += 1;
                        let order = memory.activity_order;
                        memory.get_mut(id)?.record.projection.activity_order = order;
                    }
                }
            }
        }
        self.publish_changes(Some(before));
        Ok(ids)
    }

    pub(super) fn subtree(&self, root: &ThreadId) -> Result<Vec<ThreadId>, LogError> {
        if let Tables::Disk(store) = &self.tables {
            return Ok(retry_locked(|| store.subtree_ids(root))?);
        }
        let records = self.list()?;
        if !records.iter().any(|record| record.info.id == *root) {
            return Err(StorageError::ThreadNotFound(root.clone()).into());
        }
        Ok(subtree_ids(&records, root))
    }

    pub(super) fn delete(&mut self, root: &ThreadId) -> Result<Vec<ThreadId>, LogError> {
        let ids = match &self.tables {
            Tables::Disk(_) => Vec::new(),
            Tables::Memory(_) => self.subtree(root)?,
        };
        let ids = match &mut self.tables {
            Tables::Disk(store) => {
                retry_locked(|| store.delete_subtree(root, &self.stopped_on_save))?
            }
            Tables::Memory(memory) => {
                let busy = ids.iter().any(|id| {
                    memory
                        .threads
                        .get(id)
                        .is_some_and(|thread| thread.record.projection.has_live_turn())
                        && !self.stopped_on_save.contains(id)
                });
                if busy {
                    return Err(StorageError::SubtreeTurnRunning(root.clone()).into());
                }
                for id in &ids {
                    memory.threads.remove(id);
                }
                ids
            }
        };
        for id in &ids {
            self.stopped_on_save.remove(id);
            self.events
                .publish_from_writer(EngineEvent::ThreadDeleted { thread: id.clone() });
        }
        Ok(ids)
    }
}

fn subtree_ids(records: &[ThreadRecord], root: &ThreadId) -> Vec<ThreadId> {
    let mut children: HashMap<_, Vec<_>> = HashMap::new();
    for record in records {
        if let Some(parent) = &record.info.parent {
            children.entry(parent).or_default().push(&record.info.id);
        }
    }
    let mut visit = vec![root];
    let mut visited = HashSet::new();
    while let Some(id) = visit.pop() {
        if visited.insert(id)
            && let Some(children) = children.get(id)
        {
            visit.extend(children);
        }
    }
    let mut ids: Vec<_> = visited.into_iter().cloned().collect();
    ids.sort_unstable();
    ids
}

fn capped_mode(record: &ThreadRecord, index: &HashMap<&ThreadId, &ThreadRecord>) -> PermissionMode {
    let mut mode = known(record.permission_mode);
    let mut parent = record.info.parent.as_ref();
    for _ in 0..index.len() {
        let Some(record) = parent.and_then(|id| index.get(id)) else {
            break;
        };
        mode = mode.min(known(record.permission_mode));
        parent = record.info.parent.as_ref();
    }
    mode
}

#[cfg(test)]
thread_local! {
    pub(super) static PREVIEW_REBUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
