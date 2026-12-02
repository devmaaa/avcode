//! The SQLite connection and its bounded work queue.

#[cfg(test)]
mod control_parity;
mod recovery;
#[cfg(test)]
mod recovery_tests;
use recovery::recover_thread;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use avcode_events::{ThreadActivity, ThreadId};
use avcode_storage::{StorageError, Store, ThreadRecord};
use tokio::sync::mpsc;

use crate::event_delivery::EventSender;
use crate::harness_process::{ProcessJournal, RestartRecovery};
use crate::thread_log::LogError;

use super::backend::{Backend, MemoryThreads, Tables};
use super::opening::{DataFolderLease, DatabaseOpenError, StorageUpgradeNotice, lock_database};
use super::{Append, MAX_APPEND_BATCH, PreparationProgress, SavedThreads, StorageConfig, Work};

pub(crate) const PREPARATION_HEAD_START: Duration = Duration::from_millis(2);
const MAX_PREPARATION_HEAD_STARTS: u8 = 8;

#[derive(Debug)]
pub(crate) struct StorageThread {
    sender: mpsc::Sender<Work>,
    stopping: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    lease: Option<DataFolderLease>,
}

impl StorageThread {
    pub(super) fn start(
        config: StorageConfig,
        sender: mpsc::Sender<Work>,
        inbox: mpsc::Receiver<Work>,
        events: EventSender,
        notice: Option<StorageUpgradeNotice>,
    ) -> std::io::Result<(Self, SavedThreads)> {
        let (ready, startup) = std::sync::mpsc::sync_channel(1);
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = stopping.clone();
        let worker =
            thread::Builder::new()
                .name("avcode-storage".into())
                .spawn(move || match open(config, events, notice) {
                    Ok((backend, ids, lease)) => {
                        if ready.send(Ok((ids, lease.clone()))).is_ok() {
                            run(backend, inbox, &stop);
                        } else {
                            drop(backend);
                        }
                        drop(lease);
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error));
                    }
                })?;
        let mut guard = Self {
            sender,
            stopping,
            worker: Some(worker),
            lease: None,
        };
        let (ids, lease) = startup
            .recv()
            .map_err(std::io::Error::other)?
            .map_err(std::io::Error::other)?;
        guard.lease = lease;
        Ok((guard, ids))
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn snapshot_depth(&self) -> usize {
        self.sender.max_capacity() - self.sender.capacity()
    }

    pub(crate) fn take_lease(&mut self) -> Option<DataFolderLease> {
        self.lease.take()
    }
}

impl Drop for StorageThread {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        // Wake an idle writer. A full queue already wakes it. It closes
        // intake and drains the work already accepted before releasing SQLite.
        let _ = self.sender.try_send(Work::Shutdown);
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            log::error!("the storage thread stopped unexpectedly");
        }
    }
}

fn open(
    config: StorageConfig,
    events: EventSender,
    notice: Option<StorageUpgradeNotice>,
) -> Result<(Backend, SavedThreads, Option<DataFolderLease>), DatabaseOpenError> {
    let path = match config {
        StorageConfig::Disk(path) => path,
        StorageConfig::Memory(logs) => {
            let backend = Backend::new(Tables::Memory(MemoryThreads::new(logs)), events);
            return Ok((backend, SavedThreads::default(), None));
        }
    };
    let (resolved, lock) = lock_database(&path)?;
    let mut journal = ProcessJournal::open(&resolved);
    let (backend, mut ids) = load(&resolved, events, &journal, notice)
        .map_err(|error| DatabaseOpenError::storage(&path, error))?;
    journal.clear();
    ids.database_path = Some(resolved);
    ids.process_journal = Some(journal);
    Ok((backend, ids, Some(lock)))
}

fn load(
    path: &Path,
    events: EventSender,
    journal: &ProcessJournal,
    mut upgrade: Option<StorageUpgradeNotice>,
) -> Result<(Backend, SavedThreads), StorageError> {
    let mut store = retry_locked(|| {
        Store::open_with_upgrade_notice(path, |copy| {
            log::info!("Upgrading the thread database");
            if let Some(notice) = upgrade.take() {
                notice.send(copy);
            }
        })
    })?;
    drop(upgrade);
    let records = retry_locked(|| store.list_threads())?;
    let retirement = store.check_upgrade_copy();
    let mut repairs = Vec::new();
    let mut examined = Vec::with_capacity(records.len());
    let mut ids = Vec::with_capacity(records.len());
    let mut archived = std::collections::HashSet::new();
    for record in records {
        let notice = restart_notice(journal, &record);
        let id = record.info.id;
        if record.projection.archived {
            archived.insert(id.clone());
        }
        examined.push((
            id.clone(),
            record.projection.activity != ThreadActivity::Unknown,
        ));
        let entries = recover_thread(&store, &id, record.projection, journal, notice)?;
        if !entries.is_empty() {
            repairs.push((id.clone(), entries));
        }
        ids.push(id);
    }
    let batch: Vec<_> = repairs
        .iter()
        .flat_map(|(id, entries)| entries.iter().map(move |entry| (id, entry)))
        .collect();
    retry_locked(|| store.commit_restart_repair(&batch, &examined))?;
    let kept_upgrade_copy =
        retirement.and_then(|retirement| store.finish_upgrade_copy_retirement(retirement));
    Ok((
        Backend::new(Tables::Disk(store), events),
        SavedThreads {
            ids,
            database_path: None,
            archived,
            process_journal: None,
            kept_upgrade_copy,
        },
    ))
}

fn restart_notice(journal: &ProcessJournal, record: &ThreadRecord) -> Option<&'static str> {
    let may_hold_session = record.harness_session_id.is_some();
    match journal.stop_for(&record.info.id)? {
        RestartRecovery::AlreadyGone => {
            Some("The previous harness process group had already exited.")
        }
        RestartRecovery::Stopped => {
            Some("avcode stopped the previous harness process group after restart.")
        }
        RestartRecovery::Unverified if may_hold_session => Some(
            "avcode could not verify the previous harness process. It may still hold this harness session.",
        ),
        RestartRecovery::StopFailed if may_hold_session => Some(
            "avcode could not confirm that the previous harness process stopped. It may still hold this harness session.",
        ),
        _ => None,
    }
}

fn run(mut backend: Backend, mut inbox: mpsc::Receiver<Work>, stopping: &AtomicBool) {
    let mut deferred = None;
    let mut preparation = PreparationWriter::default();
    loop {
        if stopping.load(Ordering::Acquire) {
            inbox.close();
        }
        let Some(work) = deferred.take().or_else(|| inbox.blocking_recv()) else {
            break;
        };
        match work {
            Work::Operation(run) => {
                run(&mut backend);
                preparation.foreground_finished = Some(Instant::now());
            }
            Work::Preparation { thread, ack } => {
                if !stopping.load(Ordering::Acquire) && !ack.is_closed() {
                    let _ = ack.send(preparation.slice(&mut backend.tables, thread));
                }
            }
            Work::Append(first) => {
                let batch = collect_batch(first, &mut inbox, &mut deferred);
                commit(&mut backend, batch);
                preparation.foreground_finished = Some(Instant::now());
            }
            Work::Shutdown => inbox.close(),
        }
    }
    preparation.close(&backend.tables);
}

#[derive(Default)]
struct PreparationWriter {
    foreground_finished: Option<Instant>,
    head_starts: u8,
    unfinished: std::collections::HashSet<ThreadId>,
}

impl PreparationWriter {
    fn slice(
        &mut self,
        tables: &mut Tables,
        thread: ThreadId,
    ) -> Result<PreparationProgress, LogError> {
        let Tables::Disk(store) = tables else {
            return Ok(PreparationProgress::Ready);
        };
        // Let a foreground transaction's caller submit its next operation.
        // Cap the number of head starts so sustained traffic also makes room
        // for preparation.
        if self.head_starts < MAX_PREPARATION_HEAD_STARTS
            && self
                .foreground_finished
                .take()
                .is_some_and(|when| when.elapsed() < PREPARATION_HEAD_START)
        {
            self.head_starts += 1;
            return Ok(PreparationProgress::Yielded);
        }
        self.head_starts = 0;
        match store.prepare_control_slice(&thread) {
            Ok(Some(_)) => {
                self.unfinished.remove(&thread);
                Ok(PreparationProgress::Ready)
            }
            Ok(None) => {
                self.unfinished.insert(thread);
                Ok(PreparationProgress::More)
            }
            Err(StorageError::Locked(_)) => Ok(PreparationProgress::Locked),
            Err(error) => Err(error.into()),
        }
    }

    fn close(&self, tables: &Tables) {
        if !self.unfinished.is_empty()
            && let Tables::Disk(store) = tables
            && let Err(error) = store.retain_preparation_wal_on_close()
        {
            log::warn!("could not retain the preparation WAL on close: {error}");
        }
    }
}

fn collect_batch(
    first: Append,
    inbox: &mut mpsc::Receiver<Work>,
    deferred: &mut Option<Work>,
) -> Vec<Append> {
    let mut count = append_count(&first);
    let mut batch = vec![first];
    // Group only the appends already queued. Other operations are barriers.
    while count < MAX_APPEND_BATCH {
        match inbox.try_recv() {
            Ok(Work::Append(append)) if count + append_count(&append) <= MAX_APPEND_BATCH => {
                count += append_count(&append);
                batch.push(append);
            }
            Ok(other) => {
                *deferred = Some(other);
                break;
            }
            Err(_) => break,
        }
    }
    batch
}

fn append_count(append: &Append) -> usize {
    append.entries.len() + append.checkpoints.len()
}

fn commit(backend: &mut Backend, batch: Vec<Append>) {
    let result = append(backend, &batch);
    if batch.len() > 1
        && matches!(
            result,
            Err(StorageError::SequenceMismatch { .. }
                | StorageError::ThreadNotFound(_)
                | StorageError::InvalidJson(_)
                | StorageError::IntegerOutOfRange { .. }
                | StorageError::Sqlite(_))
        )
    {
        // A rejected entry rolls back the batch. Isolate the failure so that
        // an invalid entry on one thread does not stop its neighbors.
        for item in batch {
            let result = append(backend, std::slice::from_ref(&item));
            acknowledge(item.ack, result.map_err(LogError::from));
        }
    } else {
        let result = result.map_err(LogError::from);
        for item in batch {
            acknowledge(item.ack, result.clone());
        }
    }
}

fn acknowledge(
    ack: tokio::sync::oneshot::Sender<Result<(), LogError>>,
    result: Result<(), LogError>,
) {
    if let Err(Err(error)) = ack.send(result) {
        log::error!("a submitted thread append could not be saved: {error}");
    }
}

fn append(backend: &mut Backend, batch: &[Append]) -> Result<(), StorageError> {
    let entries: Vec<_> = batch
        .iter()
        .flat_map(|item| item.entries.iter().map(|entry| (&item.thread, entry)))
        .collect();
    let before = backend.before_append(entries.iter().copied());
    let checkpoints: Vec<_> = batch
        .iter()
        .flat_map(|item| {
            item.checkpoints
                .iter()
                .map(|checkpoint| (&item.thread, checkpoint))
        })
        .collect();
    let assignments: Vec<_> = batch
        .iter()
        .filter_map(|item| {
            item.assignment
                .as_ref()
                .map(|result| (&item.thread, result))
        })
        .collect();
    let mut previews = match &mut backend.tables {
        Tables::Disk(store) => {
            retry_locked(|| store.append_with_results(&entries, &checkpoints, &assignments))?
        }
        Tables::Memory(_) => Vec::new(),
    }
    .into_iter();
    for item in batch {
        if let Some(end) = &item.end {
            end.saved();
        }
        let entries = item
            .entries
            .iter()
            .map(|entry| previews.next().flatten().unwrap_or_else(|| entry.clone()));
        backend.publish_committed(&item.thread, entries, item.live);
    }
    backend.publish_changes(before);
    Ok(())
}

pub(super) fn retry_locked<T>(
    mut operation: impl FnMut() -> Result<T, StorageError>,
) -> Result<T, StorageError> {
    // Store already waits up to two seconds for SQLite's busy handler.
    // Retry short lock failures as well, without starting another attempt
    // after the initial 100 ms. Only the storage thread ever sleeps here.
    let started = Instant::now();
    loop {
        match operation() {
            Err(StorageError::Locked(_)) if started.elapsed() < Duration::from_millis(100) => {
                thread::sleep(Duration::from_millis(10));
            }
            result => return result,
        }
    }
}

#[cfg(test)]
mod tests;
