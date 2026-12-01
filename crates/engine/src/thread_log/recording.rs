//! Numbers, saves and publishes entries in one thread log.

use std::time::{SystemTime, UNIX_EPOCH};

use avcode_events::{
    EngineEvent, RejectionKind, RequestId, Seq, ThreadEvent, ThreadId, ThreadLogEntry,
};
use avcode_storage::ThreadRecord;

use crate::event_delivery::EventSender;
use crate::thread_log::LogError;
use crate::thread_recovery::close_interrupted;
use crate::thread_store::ThreadStore;
use crate::turn_stop::TurnEndCommit;

#[path = "native.rs"]
mod native;

pub(crate) struct ThreadLogRecorder {
    pub(crate) id: ThreadId,
    store: ThreadStore,
    next_seq: Seq,
    pub(crate) request: Option<RequestId>,
    events: EventSender,
    native: native::Ownership,
}

impl ThreadLogRecorder {
    pub(crate) fn new(
        id: ThreadId,
        store: ThreadStore,
        last_seq: Option<Seq>,
        events: EventSender,
    ) -> Self {
        Self {
            id,
            store,
            next_seq: last_seq.map_or(Seq::FIRST, Seq::next),
            request: None,
            events,
            native: native::Ownership::default(),
        }
    }

    /// Opens a saved log on demand and repairs an interrupted turn.
    pub(crate) async fn open(
        record: &ThreadRecord,
        store: ThreadStore,
        events: EventSender,
    ) -> Result<(Self, Vec<ThreadLogEntry>, Vec<ThreadLogEntry>), LogError> {
        let id = &record.info.id;
        let entries = store.read_after(id, None).await?;
        let mut log = Self::new(
            id.clone(),
            store,
            entries.last().map(|entry| entry.seq),
            events,
        );
        log.native = native::Ownership::from_log(&entries);
        let repaired = if log.store.is_durable() {
            Vec::new()
        } else {
            log.append(close_interrupted(&entries), false).await?
        };
        Ok((log, entries, repaired))
    }

    pub(crate) fn next_seq(&self) -> Seq {
        self.next_seq
    }

    pub(crate) fn begin_native_turn(&mut self, start: Seq) {
        self.native.turn = Some(start);
    }

    pub(crate) async fn begin(&mut self, text: String) -> Result<(), LogError> {
        self.record(ThreadEvent::UserMessage { text }).await
    }

    pub(crate) async fn prompt_accepted(&self, seq: Seq) {
        if let Some(request) = self.request {
            self.publish(EngineEvent::PromptAccepted {
                thread: self.id.clone(),
                request,
                seq,
            })
            .await;
        }
    }

    pub(crate) async fn record(&mut self, event: ThreadEvent) -> Result<(), LogError> {
        self.record_batch(vec![event]).await
    }

    pub(crate) async fn write_delegation(
        &mut self,
        events: Vec<ThreadEvent>,
        write: avcode_storage::DelegationWrite,
    ) -> Result<(), LogError> {
        let time_ms = now_ms();
        let mut seq = self.next_seq;
        let entries = events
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
            .collect();
        self.store
            .write_delegation(self.id.clone(), entries, write)
            .await?;
        self.next_seq = seq;
        Ok(())
    }

    pub(crate) fn batches_chunks(&self) -> bool {
        self.store.is_durable()
    }

    pub(crate) async fn record_batch(&mut self, events: Vec<ThreadEvent>) -> Result<(), LogError> {
        self.append(events, true).await.map(drop)
    }

    async fn append(
        &mut self,
        events: Vec<ThreadEvent>,
        live: bool,
    ) -> Result<Vec<ThreadLogEntry>, LogError> {
        let mut seq = self.next_seq;
        let time_ms = now_ms();
        let entries: Vec<_> = events
            .into_iter()
            .flat_map(|event| self.native.attribute(event))
            .map(|event| {
                let event = match avcode_storage::bound_tool_payload(&event) {
                    std::borrow::Cow::Owned(bounded) => bounded,
                    std::borrow::Cow::Borrowed(_) => event,
                };
                let entry = ThreadLogEntry {
                    seq,
                    time_ms,
                    event,
                };
                seq = seq.next();
                entry
            })
            .collect();
        self.store.append_batch(&self.id, &entries, live).await?;
        self.next_seq = seq;
        Ok(entries)
    }

    pub(crate) async fn save(&mut self, event: ThreadEvent) -> Result<ThreadLogEntry, LogError> {
        let seq = self.next_seq;
        let entry = ThreadLogEntry {
            seq,
            time_ms: now_ms(),
            event,
        };
        self.store
            .append_batch(&self.id, std::slice::from_ref(&entry), false)
            .await?;
        self.next_seq = seq.next();
        Ok(entry)
    }

    pub(crate) async fn end(
        &mut self,
        event: ThreadEvent,
        live: bool,
        end: TurnEndCommit,
    ) -> Result<ThreadLogEntry, LogError> {
        let entry = ThreadLogEntry {
            seq: self.next_seq,
            time_ms: now_ms(),
            event,
        };
        self.store.append_end(&self.id, &entry, live, end).await?;
        self.native.turn = None;
        self.next_seq = self.next_seq.next();
        Ok(entry)
    }

    pub(crate) async fn save_harness_session_id(
        &mut self,
        id: String,
        replaced: bool,
    ) -> Result<(), LogError> {
        if !replaced {
            return self
                .store
                .set_harness_session_id(&self.id, id, now_ms())
                .await;
        }
        let event = ThreadEvent::HarnessSessionReset;
        self.store
            .replace_harness_session(
                self.id.clone(),
                id,
                ThreadLogEntry {
                    seq: self.next_seq,
                    time_ms: now_ms(),
                    event: event.clone(),
                },
            )
            .await?;
        drop(self.native.attribute(event));
        self.next_seq = self.next_seq.next();
        Ok(())
    }

    pub(crate) async fn publish_entry(&self, entry: ThreadLogEntry) {
        self.publish(EngineEvent::Thread {
            thread: self.id.clone(),
            entry,
        })
        .await;
    }

    pub(crate) async fn replay(&self, after: Option<Seq>) {
        match self.store.read_after(&self.id, after).await {
            Ok(entries) => self.publish_replay(entries, after).await,
            Err(error) => {
                self.reject(
                    RejectionKind::Storage,
                    &format!("could not read the thread log: {error}"),
                )
                .await;
            }
        }
    }

    pub(crate) async fn publish_replay(&self, entries: Vec<ThreadLogEntry>, after: Option<Seq>) {
        let mut expected = after.map_or(Seq::FIRST, |seq| Seq(seq.0.saturating_add(1)));
        for entry in &entries {
            if entry.seq != expected {
                self.reject(
                    RejectionKind::ReplayGap,
                    &format!(
                        "thread log expected entry {expected} before entry {}",
                        entry.seq
                    ),
                )
                .await;
                return;
            }
            expected = entry.seq.next();
        }
        self.publish(EngineEvent::ThreadReplay {
            thread: self.id.clone(),
            entries,
        })
        .await;
    }

    pub(crate) async fn reject(&self, kind: RejectionKind, reason: &str) {
        self.publish(EngineEvent::CommandRejected {
            thread: Some(self.id.clone()),
            request: self.request,
            kind,
            reason: reason.to_owned(),
        })
        .await;
    }

    pub(crate) async fn save_failed(&self, error: &LogError) {
        let reason = format!("Could not save the turn: {error}");
        log::error!("thread {}: {reason}", self.id);
        if self
            .store
            .save_failed(&self.id, reason.clone())
            .await
            .is_err()
        {
            self.publish(EngineEvent::ThreadSaveFailed {
                thread: self.id.clone(),
                reason,
            })
            .await;
        }
    }

    async fn publish(&self, event: EngineEvent) {
        // An error means the app has gone; there is nobody left to tell.
        self.events.publish(event).await;
    }
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}
