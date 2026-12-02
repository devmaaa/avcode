//! Reopens a saved thread and reconciles its log with its current mode limit.

use avcode_events::{PermissionModeCause, RejectionKind, ThreadEvent, ThreadId};

use crate::thread_log::recording::ThreadLogRecorder;
use crate::thread_mode::{SessionModes, ThreadMode, from_log, known, parent_limit};
use crate::thread_task::{ThreadAction, ThreadCommand, record_subtree_stop};

use super::{EngineTask, Rejection};

impl EngineTask {
    pub(super) async fn resume_routing(&mut self, thread: ThreadId, commands: Vec<ThreadCommand>) {
        self.prune_tool_server();
        if let Some(slot) = self.threads.get_mut(&thread)
            && slot.as_ref().is_some_and(|inbox| inbox.is_closed())
        {
            *slot = None;
        }
        for command in commands {
            self.route(thread.clone(), command).await;
        }
    }

    pub(super) async fn route(&mut self, thread: ThreadId, command: ThreadCommand) {
        let request = command.request;
        if let Err(rejection) = self.dispatch_thread(&thread, command).await {
            self.reject(Some(thread), request, rejection).await;
        }
    }

    pub(super) async fn dispatch_thread(
        &mut self,
        thread: &ThreadId,
        command: ThreadCommand,
    ) -> Result<(), Rejection> {
        let command = match self.threads.get(thread) {
            Some(Some(inbox)) => match inbox.send(command) {
                Ok(()) => return Ok(()),
                Err(error) => error.0,
            },
            Some(None) => command,
            None => {
                return Err(Rejection(
                    RejectionKind::ThreadNotFound,
                    format!("no thread {thread}"),
                ));
            }
        };
        self.open_saved(thread, command).await
    }

    pub(super) async fn open_saved(
        &mut self,
        thread: &ThreadId,
        command: ThreadCommand,
    ) -> Result<(), Rejection> {
        if !needs_reopening(&command.action)? {
            return Ok(());
        }
        let record = self.store.thread(thread).await?;
        let (mut log, mut entries, mut repaired) =
            ThreadLogRecorder::open(&record, self.store.clone(), self.events.clone())
                .await
                .map_err(|error| {
                    Rejection(
                        RejectionKind::Storage,
                        format!("could not open the thread log: {error}"),
                    )
                })?;
        let logged = from_log(&entries);
        let saved = logged.min(known(record.permission_mode));
        let ancestors = self
            .modes
            .ancestors(&self.store, record.info.parent.clone())
            .await?;
        let own = self.modes.channel(thread.clone(), saved);
        let effective = self.modes.narrow(&own, saved);
        if effective < logged {
            // Reconcile a newer record or a narrowing whose first save failed.
            // This also replaces any older waiting choice before a prompt.
            repaired.push(
                log.save(ThreadEvent::PermissionModeChanged {
                    requested: effective,
                    effective,
                    cause: PermissionModeCause::Unknown,
                })
                .await?,
            );
        }
        match command.action {
            ThreadAction::Replay { after } => {
                log.request = command.request;
                let limit = parent_limit(&ancestors);
                if effective > limit {
                    let limit = self.modes.narrow(&own, limit);
                    let entry = log
                        .save(ThreadEvent::PermissionModeChanged {
                            requested: effective,
                            effective: limit,
                            cause: PermissionModeCause::Parent,
                        })
                        .await?;
                    repaired.push(entry);
                }
                log.publish_replay(
                    entries
                        .into_iter()
                        .chain(repaired)
                        .filter(|entry| after.is_none_or(|after| entry.seq > after))
                        .collect(),
                    after,
                )
                .await;
            }
            ThreadAction::RecordSubtreeStop(recorded) => {
                for entry in repaired {
                    log.publish_entry(entry).await;
                }
                record_subtree_stop(&mut log, recorded).await;
            }
            action => {
                for entry in repaired {
                    log.publish_entry(entry.clone()).await;
                    entries.push(entry);
                }
                let folder =
                    Self::select_folder(&record.info.driver, record.working_directory.as_deref())?;
                let session = self.open_session(&record)?;
                let mode = ThreadMode::new(
                    own,
                    ancestors,
                    self.modes.changed.clone(),
                    folder,
                    &entries,
                    SessionModes::read(&*session),
                );
                self.spawn(
                    log,
                    session,
                    mode,
                    Some(ThreadCommand {
                        action,
                        request: command.request,
                        stop: command.stop,
                    }),
                );
            }
        }
        Ok(())
    }
}

fn needs_reopening(action: &ThreadAction) -> Result<bool, Rejection> {
    match action {
        ThreadAction::StopBackground => Err(Rejection(
            RejectionKind::NoTurnRunning,
            "no turn is running".into(),
        )),
        #[cfg(test)]
        ThreadAction::Cancel => Err(Rejection(
            RejectionKind::NoTurnRunning,
            "no turn is running".into(),
        )),
        ThreadAction::AnswerPermission { .. } | ThreadAction::ReadPermissionReview { .. } => {
            Err(Rejection(
                RejectionKind::PermissionNotWaiting,
                "no permission request is waiting".into(),
            ))
        }
        ThreadAction::AnswerQuestion { .. } => Err(Rejection(
            RejectionKind::QuestionNotWaiting,
            crate::questions::NO_QUESTION.into(),
        )),
        ThreadAction::Fence(_)
        | ThreadAction::SubtreeBarrier(_)
        | ThreadAction::Journal(_)
        | ThreadAction::CancelDelegated(_)
        | ThreadAction::WithdrawDelegation(_) => Ok(false),
        _ => Ok(true),
    }
}
