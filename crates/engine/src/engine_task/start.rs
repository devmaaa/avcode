//! Validates and saves a new thread before opening its first turn.

use avcode_events::{
    DriverSpec, ModelChoice, PermissionMode, PermissionModeCause, RejectionKind, RequestId, Seq,
    ThreadEvent, ThreadId, ThreadInfo, ThreadLogEntry, TurnId,
};
use avcode_storage::ThreadRecord;

use crate::thread_log::recording::{ThreadLogRecorder, now_ms};
use crate::thread_mode::{SessionModes, ThreadMode, known, parent_limit, unsupported};
use crate::thread_recovery::UNTITLED;
use crate::thread_task::{ThreadAction, ThreadCommand};
use crate::turn_stop::TurnStop;

use super::catalogues::checked_choice;
use super::{EngineTask, Rejection};

pub(super) struct ThreadStart {
    pub(super) request: RequestId,
    pub(super) id: Option<ThreadId>,
    pub(super) driver: DriverSpec,
    pub(super) parent: Option<ThreadId>,
    pub(super) working_directory: Option<String>,
    pub(super) permission_mode: PermissionMode,
    pub(super) initial_prompt: Option<String>,
    pub(super) choice: ModelChoice,
    pub(super) stop: Option<TurnStop>,
}

impl EngineTask {
    pub(super) async fn start_thread(&mut self, start: ThreadStart) -> Result<(), Rejection> {
        let ThreadStart {
            request,
            id,
            driver,
            parent,
            working_directory,
            permission_mode: requested,
            initial_prompt,
            choice,
            mut stop,
        } = start;
        let choice = checked_choice(choice)?;
        let inherited_folder = self.parent_folder(parent.as_ref()).await?;
        let working_directory = working_directory.or(inherited_folder);
        let ancestors = self.modes.ancestors(&self.store, parent.clone()).await?;
        let folder = Self::select_folder(&driver, working_directory.as_deref())?;
        let id = match id {
            Some(id) => self.check_start_id(id).await?,
            None => self.next_thread_id().await?,
        };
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
        let entries = initial_entries(
            (requested, effective),
            &choice,
            time_ms,
            initial_prompt.as_deref(),
        );
        let last = entries.last().map(|entry| entry.seq);
        let working_directory = record.working_directory.clone();
        self.store
            .create(record, entries, Some(request))
            .await
            .map_err(|error| {
                Rejection(error.kind, format!("could not save the thread: {error}"))
            })?;
        let log = ThreadLogRecorder::new(id, self.store.clone(), last, self.events.clone())
            .with_model_choice(choice)
            .with_working_directory(working_directory);
        let mode = ThreadMode::new(
            self.modes.channel(log.id.clone(), effective),
            ancestors,
            self.modes.changed.clone(),
            folder,
            None,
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

    async fn check_start_id(&mut self, id: ThreadId) -> Result<ThreadId, Rejection> {
        if self.threads.contains_key(&id) || self.store.used_thread_id(&id).await? {
            return Err(Rejection(
                RejectionKind::Other,
                "the requested thread already exists".into(),
            ));
        }
        Ok(id)
    }

    fn next_candidate(&mut self) -> ThreadId {
        #[cfg(test)]
        if let Some(id) = self.config.test_ids.pop_front() {
            return id;
        }
        crate::Engine::new_thread_id()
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

/// The mode entry, the model choice when one was made, and the first message.
fn initial_entries(
    (requested, effective): (PermissionMode, PermissionMode),
    choice: &ModelChoice,
    time_ms: u64,
    prompt: Option<&str>,
) -> Vec<ThreadLogEntry> {
    let mode = ThreadEvent::PermissionModeChanged {
        requested,
        effective,
        cause: PermissionModeCause::Person,
    };
    let choice = (!choice.is_harness_default()).then(|| ThreadEvent::ModelChoiceChanged {
        choice: choice.clone(),
    });
    let prompt = prompt.map(|text| ThreadEvent::UserMessage { text: text.into() });
    let mut seq = Seq::FIRST;
    [Some(mode), choice, prompt]
        .into_iter()
        .flatten()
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
