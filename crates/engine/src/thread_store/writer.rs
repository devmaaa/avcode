//! The SQLite connection and its bounded work queue.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use avcode_storage::{StorageError, Store};
use tokio::sync::mpsc;

use crate::event_delivery::EventSender;
use crate::thread_log::LogError;
use crate::thread_log::recording::now_ms;
use crate::thread_recovery::interrupted_entries;

use super::backend::{Backend, MemoryThreads, Tables};
use super::opening::{DatabaseOpenError, OwnerLock, lock_database};
use super::{Append, MAX_APPEND_BATCH, SavedThreads, StorageConfig, Work};

#[derive(Debug)]
pub(crate) struct StorageThread {
    sender: mpsc::Sender<Work>,
    stopping: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl StorageThread {
    pub(super) fn start(
        config: StorageConfig,
        sender: mpsc::Sender<Work>,
        inbox: mpsc::Receiver<Work>,
        events: EventSender,
    ) -> std::io::Result<(Self, SavedThreads)> {
        let (ready, startup) = std::sync::mpsc::sync_channel(1);
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = stopping.clone();
        let worker =
            thread::Builder::new()
                .name("avcode-storage".into())
                .spawn(move || match open(config, events) {
                    Ok((backend, ids, _lock)) => {
                        if ready.send(Ok(ids)).is_ok() {
                            run(backend, inbox, &stop);
                        } else {
                            drop(backend);
                        }
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error));
                    }
                })?;
        let guard = Self {
            sender,
            stopping,
            worker: Some(worker),
        };
        let ids = startup
            .recv()
            .map_err(std::io::Error::other)?
            .map_err(std::io::Error::other)?;
        Ok((guard, ids))
    }
}

impl Drop for StorageThread {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        // Wake an idle writer. If the queue is full it already has work to
        // wake it. The flag also discards queued work on shutdown.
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
) -> Result<(Backend, SavedThreads, Option<OwnerLock>), DatabaseOpenError> {
    let path = match config {
        StorageConfig::Disk(path) => path,
        StorageConfig::Memory(logs) => {
            let backend = Backend::new(Tables::Memory(MemoryThreads::new(logs)), events);
            return Ok((backend, SavedThreads::default(), None));
        }
    };
    let (resolved, lock) = lock_database(&path)?;
    let (backend, ids) =
        load(&resolved, events).map_err(|error| DatabaseOpenError::storage(&path, error))?;
    Ok((backend, ids, Some(lock)))
}

fn load(path: &Path, events: EventSender) -> Result<(Backend, SavedThreads), StorageError> {
    let mut store = retry_locked(|| Store::open(path))?;
    let records = retry_locked(|| store.list_threads())?;
    let mut repairs = Vec::new();
    let mut ids = Vec::with_capacity(records.len());
    let mut archived = std::collections::HashSet::new();
    for record in records {
        let id = record.info.id;
        if record.projection.archived {
            archived.insert(id.clone());
        }
        if record.projection.has_live_turn() {
            let last = retry_locked(|| store.last_seq(&id))?;
            let open = retry_locked(|| store.read_after(&id, record.projection.turn_started_seq))?;
            repairs.push((
                id.clone(),
                interrupted_entries(
                    record.projection.pending_permissions,
                    record.projection.pending_questions,
                    &open,
                    last,
                    now_ms(),
                ),
            ));
        }
        ids.push(id);
    }
    let batch: Vec<_> = repairs
        .iter()
        .flat_map(|(id, entries)| entries.iter().map(move |entry| (id, entry)))
        .collect();
    retry_locked(|| store.append_batch(&batch))?;
    Ok((
        Backend::new(Tables::Disk(store), events),
        SavedThreads { ids, archived },
    ))
}

fn run(mut backend: Backend, mut inbox: mpsc::Receiver<Work>, stopping: &AtomicBool) {
    let mut deferred = None;
    while let Some(work) = deferred.take().or_else(|| inbox.blocking_recv()) {
        if stopping.load(Ordering::Acquire) {
            break;
        }
        match work {
            Work::Operation(run) => run(&mut backend),
            Work::Append(first) => {
                let batch = collect_batch(first, &mut inbox, &mut deferred);
                commit(&mut backend, batch);
            }
            Work::Shutdown => break,
        }
    }
}

fn collect_batch(
    first: Append,
    inbox: &mut mpsc::Receiver<Work>,
    deferred: &mut Option<Work>,
) -> Vec<Append> {
    let mut count = first.entries.len();
    let mut batch = vec![first];
    // Group only the appends already queued. Other operations are barriers.
    while count < MAX_APPEND_BATCH {
        match inbox.try_recv() {
            Ok(Work::Append(append)) if count + append.entries.len() <= MAX_APPEND_BATCH => {
                count += append.entries.len();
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
            let _ = item.ack.send(result.map_err(LogError::from));
        }
    } else {
        let result = result.map_err(LogError::from);
        for item in batch {
            let _ = item.ack.send(result.clone());
        }
    }
}

fn append(backend: &mut Backend, batch: &[Append]) -> Result<(), StorageError> {
    let entries: Vec<_> = batch
        .iter()
        .flat_map(|item| item.entries.iter().map(|entry| (&item.thread, entry)))
        .collect();
    let before = backend.before_append(entries.iter().copied());
    let mut previews = match &mut backend.tables {
        Tables::Disk(store) => retry_locked(|| store.append_batch_with_previews(&entries))?,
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
