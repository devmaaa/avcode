//! Commits a parent ledger, its log entries and an optional child together.

use avcode_events::{EngineEvent, Seq, ThreadEvent, ThreadId, ThreadLogEntry, ThreadSummary};
use avcode_storage::{DelegationWrite, SavedDelegationLedger};

use crate::thread_log::LogError;
use crate::thread_log::recording::now_ms;

use super::ThreadStore;
use super::backend::{Backend, Tables};
use super::writer::retry_locked;

enum ParentEntries {
    Numbered(Vec<ThreadLogEntry>),
    Unnumbered(Vec<ThreadEvent>, u64),
}

impl ThreadStore {
    pub(crate) async fn delegation_ledgers(
        &self,
    ) -> Result<Vec<(ThreadId, SavedDelegationLedger)>, LogError> {
        self.ask(|backend| match &backend.tables {
            Tables::Disk(store) => Ok(retry_locked(|| store.delegation_ledgers())?),
            Tables::Memory(_) => Ok(Vec::new()),
        })
        .await
    }

    pub(crate) async fn write_delegation(
        &self,
        parent: ThreadId,
        entries: Vec<ThreadLogEntry>,
        write: DelegationWrite,
    ) -> Result<(), LogError> {
        self.commit_delegation(parent, ParentEntries::Numbered(entries), write, false)
            .await
    }

    pub(crate) async fn append_delegation(
        &self,
        parent: ThreadId,
        events: Vec<ThreadEvent>,
        write: DelegationWrite,
    ) -> Result<(), LogError> {
        self.commit_delegation(
            parent,
            ParentEntries::Unnumbered(events, now_ms()),
            write,
            false,
        )
        .await
    }

    pub(crate) async fn recover_delegation(
        &self,
        parent: ThreadId,
        events: Vec<ThreadEvent>,
        write: DelegationWrite,
    ) -> Result<(), LogError> {
        let entries = if events.is_empty() {
            ParentEntries::Numbered(Vec::new())
        } else {
            ParentEntries::Unnumbered(events, now_ms())
        };
        self.commit_delegation(parent, entries, write, true).await
    }

    async fn commit_delegation(
        &self,
        parent: ThreadId,
        entries: ParentEntries,
        write: DelegationWrite,
        publish_recovered_summary: bool,
    ) -> Result<(), LogError> {
        self.ask(move |backend| {
            let before =
                (!publish_recovered_summary).then(|| backend.before_thread_changes([&parent]));
            let (entries, child) = backend.commit_delegation(&parent, entries, &write)?;
            if let Some(summary) = &child {
                backend
                    .events
                    .publish_from_writer(EngineEvent::ThreadStarted {
                        request: None,
                        thread: summary.info.clone(),
                    });
            }
            backend.publish_entries(&parent, &entries, true);
            if publish_recovered_summary {
                backend.publish_summary(&parent);
            } else {
                backend.publish_changes(before);
            }
            if let Some(summary) = child
                && let Some((_, entries)) = &write.child
            {
                backend.publish_entries(&summary.info.id, entries, true);
                backend
                    .events
                    .publish_from_writer(EngineEvent::ThreadSummaryChanged { summary });
            }
            Ok(())
        })
        .await
    }
}

impl Backend {
    fn commit_delegation(
        &mut self,
        parent: &ThreadId,
        entries: ParentEntries,
        write: &DelegationWrite,
    ) -> Result<(Vec<ThreadLogEntry>, Option<ThreadSummary>), LogError> {
        match &mut self.tables {
            Tables::Disk(store) => match entries {
                ParentEntries::Numbered(entries) => {
                    let child = retry_locked(|| store.write_delegation(parent, &entries, write))?;
                    Ok((entries, child))
                }
                ParentEntries::Unnumbered(events, time_ms) => Ok(retry_locked(|| {
                    store.append_delegation(parent, &events, time_ms, write)
                })?),
            },
            Tables::Memory(memory) => {
                let child = write
                    .child
                    .as_ref()
                    .map(|(record, entries)| memory.prepare(record.clone(), entries))
                    .transpose()?;
                let order = memory.activity_order + 1;
                let root = memory.get_mut(parent)?;
                let entries = entries.numbered(root.log.last_seq());
                let advanced = !entries.is_empty() && root.append(&entries)?;
                if advanced {
                    root.record.projection.activity_order = order;
                }
                root.record.projection.delegations = Some(write.overview);
                if advanced {
                    memory.activity_order = order;
                }
                Ok((entries, child.map(|child| memory.insert(child))))
            }
        }
    }
}

impl ParentEntries {
    fn numbered(self, last: Option<Seq>) -> Vec<ThreadLogEntry> {
        match self {
            Self::Numbered(entries) => entries,
            Self::Unnumbered(events, time_ms) => {
                let mut seq = last.map_or(Seq::FIRST, Seq::next);
                events
                    .into_iter()
                    .map(|event| {
                        let entry = ThreadLogEntry {
                            seq,
                            time_ms,
                            event,
                        };
                        seq = seq.next();
                        entry
                    })
                    .collect()
            }
        }
    }
}
