//! Asynchronous access to thread records and logs on the storage thread.

mod backend;
mod catalogues;
mod control;
mod delegation;
mod memory_recovery;
pub(crate) mod opening;
#[cfg(test)]
mod permission_tests;
mod replay_reader;
mod updates;
mod writer;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use avcode_events::{EngineEvent, ReplayPage, RequestId, Seq, ThreadId, ThreadLogEntry};
use avcode_storage::{AssignmentResult, TerminalCheckpoint, ThreadChange, ThreadRecord};
use tokio::sync::{Semaphore, mpsc, oneshot};

use crate::event_delivery::EventSender;
use crate::thread_log::{LogError, LogStore};
use crate::turn_stop::TurnEndCommit;

use self::backend::Backend;
pub(crate) use self::control::PreparationProgress;
pub(crate) use self::replay_reader::ReplayReader;
pub(crate) use self::writer::{PREPARATION_HEAD_START, StorageThread};

const QUEUE_CAPACITY: usize = 64;
pub(crate) const MAX_APPEND_BATCH: usize = 64;

#[derive(Debug)]
pub(crate) enum StorageConfig {
    Memory(Arc<dyn LogStore>),
    Disk(PathBuf),
}

#[derive(Clone, Debug)]
pub(crate) struct ThreadStore {
    sender: mpsc::Sender<Work>,
    durable: bool,
    database_path: Option<PathBuf>,
    permission_io: Arc<Semaphore>,
}

#[derive(Default)]
pub(crate) struct SavedThreads {
    pub(crate) ids: Vec<ThreadId>,
    database_path: Option<PathBuf>,
    pub(crate) archived: HashSet<ThreadId>,
    pub(crate) process_journal: Option<crate::harness_process::ProcessJournal>,
    pub(crate) kept_upgrade_copy: Option<PathBuf>,
}

enum Work {
    Operation(Box<dyn FnOnce(&mut Backend) + Send>),
    Preparation {
        thread: ThreadId,
        ack: oneshot::Sender<Result<PreparationProgress, LogError>>,
    },
    Append(Append),
    Shutdown,
}

struct Append {
    thread: ThreadId,
    entries: Vec<ThreadLogEntry>,
    checkpoints: Vec<TerminalCheckpoint>,
    live: bool,
    end: Option<TurnEndCommit>,
    assignment: Option<AssignmentResult>,
    ack: oneshot::Sender<Result<(), LogError>>,
}

impl ThreadStore {
    #[cfg(any(test, feature = "snapshots"))]
    pub(crate) fn start(
        config: StorageConfig,
        events: EventSender,
    ) -> std::io::Result<(Self, SavedThreads, Option<StorageThread>)> {
        Self::start_with_upgrade_notice(config, events, None)
    }

    pub(crate) fn start_with_upgrade_notice(
        config: StorageConfig,
        events: EventSender,
        notice: Option<opening::StorageUpgradeNotice>,
    ) -> std::io::Result<(Self, SavedThreads, Option<StorageThread>)> {
        let (sender, inbox) = mpsc::channel(QUEUE_CAPACITY);
        let durable = matches!(config, StorageConfig::Disk(_));
        let (worker, ids) = StorageThread::start(config, sender.clone(), inbox, events, notice)?;
        Ok((
            Self {
                sender,
                durable,
                database_path: ids.database_path.clone(),
                permission_io: Arc::new(Semaphore::new(1)),
            },
            ids,
            Some(worker),
        ))
    }

    async fn ask<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Backend) -> Result<T, LogError> + Send + 'static,
    ) -> Result<T, LogError> {
        let (ack, reply) = oneshot::channel();
        self.send(
            Work::Operation(Box::new(move |backend| {
                let _ = ack.send(operation(backend));
            })),
            reply,
        )
        .await
    }

    async fn send<T>(
        &self,
        work: Work,
        reply: oneshot::Receiver<Result<T, LogError>>,
    ) -> Result<T, LogError> {
        self.sender.send(work).await.map_err(|_| unavailable())?;
        reply.await.map_err(|_| unavailable())?
    }

    async fn read_for_permission<T: Send + 'static>(
        &self,
        read: impl FnOnce(&mut Backend) -> Result<T, LogError> + Send + 'static,
    ) -> Result<T, LogError> {
        // Keep the slot with the storage operation, even if the reader times out.
        let permit = self
            .permission_io
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| unavailable())?;
        let (ack, reply) = oneshot::channel();
        self.send(
            Work::Operation(Box::new(move |backend| {
                let _permit = permit;
                if !ack.is_closed() {
                    let _ = ack.send(read(backend));
                }
            })),
            reply,
        )
        .await
    }

    pub(crate) async fn create(
        &self,
        record: ThreadRecord,
        entries: Vec<ThreadLogEntry>,
        request: Option<RequestId>,
    ) -> Result<(), LogError> {
        self.ask(move |store| {
            let summary = store.create(record, &entries)?;
            store
                .events
                .publish_from_writer(EngineEvent::ThreadStarted {
                    request,
                    thread: summary.info.clone(),
                });
            store.publish_entries(&summary.info.id, &entries, true);
            store
                .events
                .publish_from_writer(EngineEvent::ThreadSummaryChanged { summary });
            Ok(())
        })
        .await
    }

    pub(crate) async fn thread(&self, thread: &ThreadId) -> Result<ThreadRecord, LogError> {
        let thread = thread.clone();
        self.ask(move |store| store.thread(&thread)).await
    }

    pub(crate) async fn used_thread_id(&self, thread: &ThreadId) -> Result<bool, LogError> {
        let thread = thread.clone();
        self.ask(move |store| store.used_thread_id(&thread)).await
    }

    pub(crate) async fn list(
        &self,
        request: RequestId,
        include_archived: bool,
    ) -> Result<(), LogError> {
        self.ask(move |store| {
            let threads = store.summaries(include_archived)?;
            store
                .events
                .publish_from_writer(EngineEvent::ThreadList { request, threads });
            Ok(())
        })
        .await
    }

    pub(crate) async fn change(
        &self,
        thread: &ThreadId,
        change: ThreadChange,
        time_ms: u64,
    ) -> Result<Vec<ThreadId>, LogError> {
        let thread = thread.clone();
        self.ask(move |store| store.change(&thread, &change, time_ms))
            .await
    }

    pub(crate) async fn subtree(&self, thread: &ThreadId) -> Result<Vec<ThreadId>, LogError> {
        let thread = thread.clone();
        self.ask(move |store| store.subtree(&thread)).await
    }

    pub(crate) async fn delete(&self, thread: &ThreadId) -> Result<Vec<ThreadId>, LogError> {
        let thread = thread.clone();
        self.ask(move |store| store.delete(&thread)).await
    }

    pub(crate) async fn save_failed(
        &self,
        thread: &ThreadId,
        reason: String,
    ) -> Result<(), LogError> {
        let thread = thread.clone();
        self.ask(move |store| {
            store.save_failed(&thread, reason);
            Ok(())
        })
        .await
    }

    pub(crate) async fn set_harness_session_id(
        &self,
        thread: &ThreadId,
        id: String,
        time_ms: u64,
    ) -> Result<(), LogError> {
        let thread = thread.clone();
        self.ask(move |store| store.set_harness_session_id(&thread, &id, time_ms))
            .await
    }

    pub(crate) fn is_durable(&self) -> bool {
        self.durable
    }

    pub(crate) async fn replace_harness_session(
        &self,
        thread: ThreadId,
        id: String,
        notice: ThreadLogEntry,
    ) -> Result<(), LogError> {
        self.ask(move |store| store.replace_harness_session(&thread, &id, &notice))
            .await
    }

    pub(crate) async fn append_batch(
        &self,
        thread: &ThreadId,
        entries: &[ThreadLogEntry],
        live: bool,
    ) -> Result<(), LogError> {
        self.append(thread, entries, Vec::new(), live, (None, None))
            .await
    }

    pub(crate) async fn append_with_checkpoints(
        &self,
        thread: &ThreadId,
        entries: &[ThreadLogEntry],
        checkpoints: Vec<TerminalCheckpoint>,
        live: bool,
    ) -> Result<(), LogError> {
        self.append(thread, entries, checkpoints, live, (None, None))
            .await
    }

    pub(crate) async fn append_end(
        &self,
        thread: &ThreadId,
        entry: &ThreadLogEntry,
        live: bool,
        end: TurnEndCommit,
        assignment: Option<AssignmentResult>,
    ) -> Result<(), LogError> {
        self.append(
            thread,
            std::slice::from_ref(entry),
            Vec::new(),
            live,
            (Some(end), assignment),
        )
        .await
    }

    async fn append(
        &self,
        thread: &ThreadId,
        entries: &[ThreadLogEntry],
        checkpoints: Vec<TerminalCheckpoint>,
        live: bool,
        (end, assignment): (Option<TurnEndCommit>, Option<AssignmentResult>),
    ) -> Result<(), LogError> {
        if entries.is_empty() && (checkpoints.is_empty() || !self.durable) {
            return Ok(());
        }
        if !self.durable {
            let (thread, entries) = (thread.clone(), entries.to_vec());
            return self
                .ask(move |store| {
                    let before = store.before_append(entries.iter().map(|entry| (&thread, entry)));
                    store.append_memory(&thread, &entries)?;
                    if let Some(assignment) = assignment {
                        store.remember_memory_assignment(&thread, assignment)?;
                    }
                    if let Some(end) = end {
                        end.saved();
                    }
                    store.publish_entries(&thread, &entries, live);
                    store.publish_changes(before);
                    Ok(())
                })
                .await;
        }
        let (ack, reply) = oneshot::channel();
        self.send(
            Work::Append(Append {
                thread: thread.clone(),
                entries: entries.to_vec(),
                checkpoints,
                live,
                end,
                assignment,
                ack,
            }),
            reply,
        )
        .await
    }

    pub(crate) fn replay_reader(&self, events: EventSender) -> Option<ReplayReader> {
        let path = self.database_path.as_ref()?.clone();
        match ReplayReader::start(path, events) {
            Ok(reader) => Some(reader),
            Err(error) => {
                log::warn!("could not start the replay reader: {error}");
                None
            }
        }
    }

    pub(crate) async fn replay_page(
        &self,
        thread: &ThreadId,
        after: Option<Seq>,
        range: ReplayPage,
        request: Option<RequestId>,
    ) -> Result<(), LogError> {
        let thread = thread.clone();
        self.ask(move |store| {
            let page = store.read_page(&thread, after, range)?;
            store
                .events
                .publish_from_writer(EngineEvent::ThreadReplayPage {
                    thread,
                    request,
                    page,
                });
            Ok(())
        })
        .await
    }

    pub(crate) async fn read_permission_scan(
        &self,
        thread: ThreadId,
        after: Seq,
        through: Seq,
    ) -> Result<avcode_events::ThreadLogPage, LogError> {
        self.read_for_permission(move |store| {
            store.read_page(
                &thread,
                Some(after),
                ReplayPage {
                    before: Some(through.next()),
                    limit: 128,
                    forward: true,
                },
            )
        })
        .await
    }

    pub(crate) async fn read_permission_entries(
        &self,
        thread: ThreadId,
        addresses: Vec<Seq>,
    ) -> Result<Vec<ThreadLogEntry>, LogError> {
        let mut entries = Vec::with_capacity(addresses.len());
        let mut bytes = 0usize;
        for seq in addresses {
            let owner = thread.clone();
            let result = self
                .read_for_permission(move |store| {
                    let Some(entry) = store.read_permission_entry(&owner, seq)?.filter(|entry| {
                        entry.seq == seq
                            && !matches!(
                                entry.event,
                                avcode_events::ThreadEvent::Unknown
                                    | avcode_events::ThreadEvent::LogEntryTooLarge { .. }
                                    | avcode_events::ThreadEvent::LogEntryUnreadable
                            )
                    }) else {
                        return Ok(None);
                    };
                    let size = serde_json::to_vec(&entry)
                        .map_err(|error| LogError::new(error.to_string()))?
                        .len();
                    if size.saturating_add(bytes) > avcode_storage::MAX_PERMISSION_REVIEW_BYTES {
                        return Ok(None);
                    }
                    if !store.permission_original_matches(&owner, &entry)? {
                        return Ok(None);
                    }
                    Ok(Some((entry, size)))
                })
                .await?;
            let Some((entry, size)) = result else {
                return Err(LogError::new(
                    "a permission evidence entry could not be verified",
                ));
            };
            bytes += size;
            entries.push(entry);
        }
        Ok(entries)
    }

    pub(crate) async fn read_tool_content(
        &self,
        thread: &ThreadId,
        seq: Seq,
        request: RequestId,
    ) -> Result<(), LogError> {
        let thread = thread.clone();
        self.ask(move |backend| {
            let review = backend.read_tool_content(&thread, seq)?;
            backend
                .events
                .publish_from_writer(EngineEvent::ToolContent {
                    thread,
                    seq,
                    request,
                    content: review.content,
                    raw_input: review.raw_input,
                });
            Ok(())
        })
        .await
    }

    pub(crate) async fn recent_entries(
        &self,
        thread: ThreadId,
        limit: u32,
    ) -> Result<Vec<ThreadLogEntry>, LogError> {
        self.ask(move |store| {
            let page = store.read_page(
                &thread,
                None,
                ReplayPage {
                    before: None,
                    limit,
                    forward: false,
                },
            )?;
            Ok(page.entries)
        })
        .await
    }

    pub(crate) async fn read_after(
        &self,
        thread: &ThreadId,
        after: Option<Seq>,
    ) -> Result<Vec<ThreadLogEntry>, LogError> {
        let thread = thread.clone();
        self.ask(move |store| store.read_after(&thread, after))
            .await
    }
}

fn unavailable() -> LogError {
    LogError::new("the thread store has stopped")
}
