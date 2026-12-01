//! Validates and saves a new thread before opening its first turn.

use avcode_events::{
    DriverSpec, PermissionMode, PermissionModeCause, RejectionKind, RequestId, Seq, ThreadEvent,
    ThreadId, ThreadInfo, ThreadLogEntry, TurnId,
};
use avcode_storage::ThreadRecord;

use crate::thread_log::recording::{ThreadLogRecorder, now_ms};
use crate::thread_mode::{SessionModes, ThreadMode, known, parent_limit, unsupported};
use crate::thread_recovery::UNTITLED;
use crate::thread_task::{ThreadAction, ThreadCommand};
use crate::turn_stop::TurnStop;

use super::{EngineTask, Rejection};

pub(super) struct ThreadStart {
    pub(super) request: RequestId,
    pub(super) driver: DriverSpec,
    pub(super) parent: Option<ThreadId>,
    pub(super) working_directory: Option<String>,
    pub(super) permission_mode: PermissionMode,
    pub(super) initial_prompt: Option<String>,
    pub(super) stop: Option<TurnStop>,
}

impl EngineTask {
    pub(super) async fn start_thread(&mut self, start: ThreadStart) -> Result<(), Rejection> {
        let ThreadStart {
            request,
            driver,
            parent,
            working_directory,
            permission_mode: requested,
            initial_prompt,
            mut stop,
        } = start;
        let inherited_folder = self.parent_folder(parent.as_ref()).await?;
        let working_directory = working_directory.or(inherited_folder);
        let ancestors = self.modes.ancestors(&self.store, parent.clone()).await?;
        let folder = Self::select_folder(&driver, working_directory.as_deref())?;
        let id = self.next_thread_id().await?;
        if let Some(stop) = stop.as_mut() {
            stop.bind_thread(&id);
        }
        let time_ms = now_ms();
        let record = ThreadRecord {
            working_directory,
            info: ThreadInfo {
                id: id.clone(),
                parent,
                driver,
            },
            harness_session_id: None,
            title: UNTITLED.into(),
            model: None,
            permission_mode: PermissionMode::Ask,
            created_at_ms: time_ms,
            updated_at_ms: time_ms,
            projection: Default::default(),
        };
        let session = self.open_session(&record)?;
        let supported = SessionModes::read(&*session);
        let effective = supported
            .resolve(known(requested).min(parent_limit(&ancestors)))
            .ok_or_else(|| {
                Rejection(
                    RejectionKind::PermissionModeUnsupported,
                    unsupported(requested),
                )
            })?;
        let entries = initial_entries(requested, effective, time_ms, initial_prompt.as_deref());
        let last = entries.last().map(|entry| entry.seq);
        self.store
            .create(record, entries, Some(request))
            .await
            .map_err(|error| {
                Rejection(error.kind, format!("could not save the thread: {error}"))
            })?;
        let log = ThreadLogRecorder::new(id, self.store.clone(), last, self.events.clone());
        let mode = ThreadMode::new(
            self.modes.channel(log.id.clone(), effective),
            ancestors,
            self.modes.changed.clone(),
            folder,
            &[],
            supported,
        );
        let first = initial_prompt.map(|text| ThreadCommand {
            action: ThreadAction::Prompt {
                text,
                recorded: last.map(TurnId),
            },
            request: Some(request),
            stop,
        });
        self.spawn(log, session, mode, first);
        Ok(())
    }

    pub(super) async fn next_thread_id(&mut self) -> Result<ThreadId, crate::LogError> {
        loop {
            let id = self.next_candidate();
            if !self.threads.contains_key(&id) && !self.store.used_thread_id(&id).await? {
                return Ok(id);
            }
        }
    }

    fn next_candidate(&mut self) -> ThreadId {
        #[cfg(test)]
        if let Some(id) = self.config.test_ids.pop_front() {
            return id;
        }
        ThreadId::new(uuid::Uuid::new_v4().to_string())
    }

    async fn parent_folder(&self, parent: Option<&ThreadId>) -> Result<Option<String>, Rejection> {
        let Some(parent) = parent else {
            return Ok(None);
        };
        let record = self.store.thread(parent).await?;
        if record.projection.archived {
            return Err(Rejection(
                RejectionKind::ThreadArchived,
                format!("thread {parent} is archived"),
            ));
        }
        Ok(record.working_directory)
    }
}

fn initial_entries(
    requested: PermissionMode,
    effective: PermissionMode,
    time_ms: u64,
    prompt: Option<&str>,
) -> Vec<ThreadLogEntry> {
    let mut entries = vec![ThreadLogEntry {
        seq: Seq::FIRST,
        time_ms,
        event: ThreadEvent::PermissionModeChanged {
            requested,
            effective,
            cause: PermissionModeCause::Person,
        },
    }];
    if let Some(text) = prompt {
        entries.push(ThreadLogEntry {
            seq: Seq::FIRST.next(),
            time_ms,
            event: ThreadEvent::UserMessage { text: text.into() },
        });
    }
    entries
}
