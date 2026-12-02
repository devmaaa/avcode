//! Numbers, saves and publishes entries in one thread log.

use std::time::{SystemTime, UNIX_EPOCH};

use avcode_events::{
    EngineEvent, ModelChoice, PermissionId, RejectionKind, RequestId, Seq, ThreadEvent, ThreadId,
    ThreadLogEntry,
};
use avcode_storage::ThreadRecord;

use crate::event_delivery::EventSender;
use crate::thread_log::LogError;
use crate::thread_recovery::close_interrupted;
use crate::thread_store::ThreadStore;
use crate::turn_stop::TurnEndCommit;

#[path = "chunks.rs"]
mod chunks;
#[path = "native.rs"]
mod native;
#[path = "permission_read.rs"]
mod permission_read;
#[path = "permission_review.rs"]
mod permission_review;
#[path = "permission_sources.rs"]
mod permission_sources;

pub(crate) struct ThreadLogRecorder {
    pub(crate) id: ThreadId,
    store: ThreadStore,
    next_seq: Seq,
    pub(crate) request: Option<RequestId>,
    events: EventSender,
    native: native::Ownership,
    reviews: permission_review::Reviews,
    permission_read: Option<permission_read::Read>,
    model_choice: ModelChoice,
    working_directory: Option<String>,
    reported_model: Option<String>,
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
            reviews: permission_review::Reviews::default(),
            permission_read: None,
            model_choice: ModelChoice::default(),
            working_directory: None,
            reported_model: None,
        }
    }

    pub(crate) fn with_model_choice(mut self, choice: ModelChoice) -> Self {
        self.model_choice = choice;
        self
    }

    pub(crate) fn with_working_directory(mut self, working_directory: Option<String>) -> Self {
        self.working_directory = working_directory;
        self
    }

    /// The last model choice in the log, which the next turn runs with.
    pub(crate) fn model_choice(&self) -> &ModelChoice {
        &self.model_choice
    }

    /// Records a different model choice. The same choice again writes nothing.
    pub(crate) async fn choose_model(&mut self, choice: ModelChoice) -> Result<(), LogError> {
        if choice != self.model_choice {
            self.record(ThreadEvent::ModelChoiceChanged {
                choice: choice.clone(),
            })
            .await?;
            self.model_choice = choice;
        }
        if let Some(request) = self.request {
            self.publish(EngineEvent::ModelChoiceAccepted {
                thread: self.id.clone(),
                request,
            })
            .await;
        }
        Ok(())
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
        log.model_choice = record.projection.model_choice.clone();
        log.working_directory.clone_from(&record.working_directory);
        log.reported_model = last_reported_model(entries.iter().rev()).flatten();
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

    pub(crate) fn permission_review_current(
        &self,
        id: &PermissionId,
        reviewed_through: Option<Seq>,
        granting: bool,
    ) -> bool {
        reviewed_through.is_none_or(|seq| seq < self.next_seq)
            && self.reviews.current(id, reviewed_through, granting)
    }

    pub(crate) fn permission_edit_changed(&self, id: &PermissionId) -> bool {
        self.reviews.edit_changed(id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn fixture_permission_version(
        &mut self,
        id: &PermissionId,
        version: Option<Seq>,
        fixture: bool,
    ) -> Option<Seq> {
        if fixture {
            let issued = self.reviews.issue_fixture_version(id);
            version.or(issued)
        } else {
            version
        }
    }

    pub(crate) fn read_permission_review(&mut self, id: PermissionId, seq: Seq) {
        let Some(request) = self.request else { return };
        let Some(revision) = self.reviews.revision(&id, seq) else {
            self.reject_review(
                request,
                RejectionKind::PermissionNotWaiting,
                "The permission no longer waits.",
            );
            return;
        };
        if let Some(previous) = self.permission_read.take() {
            self.reject_review(
                previous.request,
                RejectionKind::Storage,
                "The permission review was replaced.",
            );
        }
        if let Some(scan) = self.reviews.begin_scan(&id, seq) {
            let through = Seq(self.next_seq.0.saturating_sub(1));
            let plan = permission_read::Plan::Scan {
                scan: Box::new(scan),
                through,
            };
            self.permission_read = Some(permission_read::Read::new(
                (id, seq, request, revision),
                self.store.clone(),
                self.id.clone(),
                plan,
            ));
        } else {
            self.read_exact_permission(id, seq, request, revision);
        }
    }

    fn read_exact_permission(
        &mut self,
        id: PermissionId,
        seq: Seq,
        request: RequestId,
        revision: Seq,
    ) {
        let Some((addresses, version, other_waiting)) = self.reviews.evidence(&id, seq) else {
            self.reject_review(
                request,
                RejectionKind::PermissionNotWaiting,
                "The permission no longer waits.",
            );
            return;
        };
        let plan = permission_read::Plan::Exact {
            addresses,
            version,
            other_waiting,
        };
        self.permission_read = Some(permission_read::Read::new(
            (id, seq, request, revision),
            self.store.clone(),
            self.id.clone(),
            plan,
        ));
    }

    pub(crate) async fn finish_permission_read(&mut self) {
        use permission_read::Outcome;
        let outcome = permission_read::Read::wait(self.permission_read.as_mut()).await;
        let Some(read) = self.permission_read.take() else {
            return;
        };
        if self.reviews.revision(&read.id, read.seq) != Some(read.revision) {
            self.reject_review(
                read.request,
                RejectionKind::PermissionReviewChanged,
                "The permission changed while its details were being read.",
            );
            return;
        }
        match outcome {
            Outcome::Scanned(scan) => {
                self.reviews.finish_scan(&scan);
                let revision = self
                    .reviews
                    .revision(&read.id, read.seq)
                    .unwrap_or(read.revision);
                self.read_exact_permission(read.id.clone(), read.seq, read.request, revision);
            }
            Outcome::Evidence(evidence) => self.publish_permission_review(&read, evidence),
            Outcome::Interrupted => self.reject_review(
                read.request,
                RejectionKind::Storage,
                "Couldn't read the permission details.",
            ),
        }
    }

    #[cfg(test)]
    pub(crate) fn hold_permission_read_for_test(&mut self) {
        self.permission_read = Some(permission_read::Read::held_for_test());
    }

    fn publish_permission_review(
        &mut self,
        read: &permission_read::Read,
        evidence: permission_read::Evidence,
    ) {
        let mut version = evidence.version.filter(|version| {
            self.reviews
                .evidence(&read.id, read.seq)
                .and_then(|(_, current, _)| current)
                == Some(*version)
        });
        if !evidence.entries.iter().any(|entry| {
            entry.seq == read.seq && matches!(&entry.event, ThreadEvent::PermissionRequest { id, .. } if id == &read.id)
        }) {
            version = None;
        }
        let delivered = self.events.publish_bounded(EngineEvent::PermissionReview {
            thread: self.id.clone(),
            id: read.id.clone(),
            seq: read.seq,
            scope_start: self.reviews.scope_start(&read.id).unwrap_or(read.seq),
            request: read.request,
            version,
            other_waiting: evidence.other_waiting,
            entries: evidence.entries,
        });
        self.reviews.issued(&read.id, version.filter(|_| delivered));
    }

    fn reject_review(&self, request: RequestId, kind: RejectionKind, reason: &str) {
        self.events
            .publish_from_writer(EngineEvent::CommandRejected {
                thread: Some(self.id.clone()),
                request: Some(request),
                kind,
                reason: reason.to_owned(),
            });
    }

    pub(crate) fn cancel_pending_review_reply(&mut self) {
        if let Some(read) = self.permission_read.take() {
            self.reject_review(
                read.request,
                RejectionKind::PermissionNotWaiting,
                "The permission no longer waits.",
            );
        }
    }

    pub(crate) async fn record_turn_context(&mut self, start: Seq) -> Result<(), LogError> {
        self.native.turn = Some(start);
        self.reviews.turn_started(start);
        if self.working_directory.is_some() || self.reported_model.is_some() {
            self.record(ThreadEvent::TurnContext {
                working_directory: self.working_directory.clone(),
                model: self.reported_model.clone(),
            })
            .await?;
        }
        Ok(())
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
        let entries: Vec<_> = events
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
            .write_delegation(self.id.clone(), entries.clone(), write)
            .await?;
        self.reviews.observe_entries(&entries);
        self.next_seq = seq;
        Ok(())
    }

    pub(crate) fn batches_output(&self) -> bool {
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
        let mut entries = Vec::with_capacity(events.len());
        let mut checkpoints = Vec::new();
        for mut event in events {
            self.reviews.observe_deferred_edit(&event);
            let (visible, checkpoint) = super::retained_output::separate(&mut event, seq);
            checkpoints.extend(checkpoint);
            if visible {
                for event in self.native.attribute(event) {
                    chunks::split(event, |event| {
                        let entry = ThreadLogEntry {
                            seq,
                            time_ms,
                            event,
                        };
                        seq = seq.next();
                        entries.push(entry);
                    });
                }
            }
        }
        self.store
            .append_with_checkpoints(&self.id, &entries, checkpoints, live)
            .await?;
        self.reviews.observe_entries(&entries);
        if let Some(model) = last_reported_model(entries.iter().rev()) {
            self.reported_model = model;
        }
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
        self.reviews.observe(&entry);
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
        self.reviews.observe(&entry);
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
        let entry = ThreadLogEntry {
            seq: self.next_seq,
            time_ms: now_ms(),
            event: ThreadEvent::HarnessSessionReset,
        };
        self.store
            .replace_harness_session(self.id.clone(), id, entry.clone())
            .await?;
        self.reviews.observe(&entry);
        drop(self.native.attribute(entry.event));
        self.reported_model = None;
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
            request: self.request,
        })
        .await;
    }

    pub(crate) fn complete_command(&self) {
        self.events.complete_command(self.request);
    }

    pub(crate) async fn background_stop_accepted(&self) {
        if let Some(request) = self.request {
            self.publish(EngineEvent::TurnStopAccepted {
                thread: Some(self.id.clone()),
                request,
            })
            .await;
        }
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

    pub(crate) async fn reject_on_save_error(&self, error: &LogError) {
        if let Some(request) = self.request
            && !self.events.discard_implicit_reply(request)
        {
            self.reject(error.kind, &error.to_string()).await;
        }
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

impl Drop for ThreadLogRecorder {
    fn drop(&mut self) {
        if let Some(read) = self.permission_read.take() {
            self.reject_review(
                read.request,
                RejectionKind::PermissionNotWaiting,
                "The permission no longer waits.",
            );
        }
    }
}

fn last_reported_model<'a>(
    mut newest: impl Iterator<Item = &'a ThreadLogEntry>,
) -> Option<Option<String>> {
    newest.find_map(|entry| match &entry.event {
        ThreadEvent::ThreadModelReported { model } => {
            Some((!model.is_empty()).then(|| model.clone()))
        }
        ThreadEvent::HarnessSessionReset | ThreadEvent::ModelChoiceChanged { .. } => Some(None),
        _ => None,
    })
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}
