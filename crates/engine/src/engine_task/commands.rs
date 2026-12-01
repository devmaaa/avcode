//! Routes the app's commands and applies changes to the thread tree.

use avcode_events::{Command, DiscoveryResult, EngineEvent, RejectionKind, RequestId, ThreadId};
use avcode_storage::ThreadChange;
use tokio::sync::oneshot;

use crate::thread_log::recording::now_ms;
use crate::thread_task::{ThreadAction, ThreadCommand};
use crate::turn_stop::{Incoming, StopAnswer, TurnStop};

use super::start::ThreadStart;
use super::{EngineTask, Rejection};

mod rebind;

impl EngineTask {
    pub(super) async fn handle(&mut self, incoming: Incoming) {
        let Incoming {
            command,
            turn,
            stop_answer,
        } = incoming;
        let (thread, request, change) = match command {
            Command::RenameThread {
                thread,
                title,
                request,
            } => (thread, request, ThreadChange::Rename(title)),
            Command::SetThreadPinned {
                thread,
                pinned,
                request,
            } => (thread, request, ThreadChange::Pin(pinned)),
            Command::SetThreadArchived {
                thread,
                archived,
                request,
            } => (thread, request, ThreadChange::Archive(archived)),
            Command::MarkThreadRead {
                thread,
                through,
                request,
            } => (thread, request, ThreadChange::Read(through)),
            Command::MarkThreadUnread { thread, request } => {
                (thread, request, ThreadChange::Unread)
            }
            Command::CancelDelegation {
                parent,
                delegation,
                request,
            } => {
                return self
                    .cancel_delegation_command(parent, delegation, request)
                    .await;
            }
            Command::StopSubtree { root, request } => {
                return self.stop_subtree_command(root, request).await;
            }
            Command::DeliverDelegationResults { parent, request } => {
                return self.deliver_command(parent, request).await;
            }
            Command::ListThreads {
                request,
                include_archived,
            } => {
                return self.list(request, include_archived).await;
            }
            Command::DeleteThread { thread, request } => {
                if let Err(rejection) = self.delete(&thread).await {
                    self.reject(Some(thread), request, rejection).await;
                }
                return;
            }
            Command::RebindWorkingFolder {
                thread,
                working_directory,
                request,
            } => {
                if let Err(rejection) = self
                    .rebind_working_folder(&thread, &working_directory)
                    .await
                {
                    self.reject(Some(thread), request, rejection).await;
                }
                return;
            }
            command => return self.dispatch_app_command(command, turn, stop_answer).await,
        };
        if let Err(error) = self.change_thread(&thread, change).await {
            self.reject(Some(thread), request, error).await;
        }
    }

    async fn change_thread(
        &mut self,
        thread: &ThreadId,
        change: ThreadChange,
    ) -> Result<(), Rejection> {
        let restored = if matches!(change, ThreadChange::Archive(false)) {
            self.store.subtree(thread).await?
        } else {
            Vec::new()
        };
        self.store.change(thread, change, now_ms()).await?;
        self.delegation.ready.extend(
            restored
                .into_iter()
                .filter(|id| self.delegation.roots.contains_key(id)),
        );
        Ok(())
    }

    async fn dispatch_app_command(
        &mut self,
        command: Command,
        turn: Option<TurnStop>,
        stop_answer: StopAnswer,
    ) {
        match command {
            Command::StartThread {
                request,
                driver,
                parent,
                working_directory,
                permission_mode,
                initial_prompt,
            } => {
                let start = ThreadStart {
                    request,
                    driver,
                    parent,
                    working_directory,
                    permission_mode,
                    initial_prompt,
                    stop: turn,
                };
                self.start_or_reject(start).await;
            }
            Command::SendPrompt {
                thread,
                text,
                request,
            } => {
                self.prompt_or_reject(thread, request, text, turn).await;
            }
            Command::CancelTurn { thread, request } => {
                self.report_thread_stop(thread, request, stop_answer).await;
            }
            Command::CancelStartThread { request, .. } => {
                self.report_stop(None, Some(request), stop_answer).await;
            }
            Command::AnswerPermission {
                thread,
                id,
                outcome,
                request,
            } => {
                self.forward(
                    thread,
                    request,
                    ThreadAction::AnswerPermission { id, outcome },
                )
                .await;
            }
            Command::AnswerQuestion {
                thread,
                id,
                answer,
                request,
            } => {
                self.forward(thread, request, ThreadAction::AnswerQuestion { id, answer })
                    .await;
            }
            Command::ReplayThread {
                thread,
                after,
                page: Some(range),
                request,
            } => {
                if let Err(error) = self.store.replay_page(&thread, after, range, request).await {
                    self.reject(Some(thread), request, error.into()).await;
                }
            }
            Command::ReplayThread {
                thread,
                after,
                request,
                page: None,
            } => {
                self.forward(thread, request, ThreadAction::Replay { after })
                    .await;
            }
            Command::SetPermissionMode {
                thread,
                mode,
                request,
            } => {
                self.forward(thread, request, ThreadAction::SetPermissionMode(mode))
                    .await;
            }
            Command::DiscoverHarnesses => self.refresh_discovery().await,
            _ => {
                self.reject(
                    None,
                    None,
                    Rejection(RejectionKind::Other, "unknown command".into()),
                )
                .await;
            }
        }
    }

    async fn prompt_or_reject(
        &mut self,
        thread: ThreadId,
        request: Option<RequestId>,
        text: String,
        turn: Option<TurnStop>,
    ) {
        if turn.is_none() && self.threads.contains_key(&thread) {
            self.reject(
                Some(thread),
                request,
                Rejection(
                    RejectionKind::TurnRunning,
                    "a turn is already running".into(),
                ),
            )
            .await;
            return;
        }
        self.route(
            thread,
            ThreadCommand {
                request,
                action: ThreadAction::Prompt {
                    text,
                    recorded: None,
                },
                stop: turn,
            },
        )
        .await;
    }

    async fn start_or_reject(&mut self, start: ThreadStart) {
        let request = start.request;
        if start.stop.is_none() {
            self.reject(
                None,
                Some(request),
                Rejection(
                    RejectionKind::Other,
                    "a start with this request id is already pending".into(),
                ),
            )
            .await;
            return;
        }
        if let Err(rejection) = self.start_thread(start).await {
            self.reject(None, Some(request), rejection).await;
        }
    }

    async fn report_thread_stop(
        &mut self,
        thread: ThreadId,
        request: Option<RequestId>,
        answer: StopAnswer,
    ) {
        self.report_stop(Some(thread.clone()), request, answer)
            .await;
        if let StopAnswer::Accepted {
            cohort: Some(cohort),
        } = answer
        {
            self.stop_parent_turn(&thread, cohort).await;
        }
    }

    async fn report_stop(
        &self,
        thread: Option<ThreadId>,
        request: Option<RequestId>,
        answer: StopAnswer,
    ) {
        let (kind, detail) = match answer {
            StopAnswer::Accepted { .. } => {
                if let Some(request) = request {
                    self.publish(EngineEvent::TurnStopAccepted { thread, request })
                        .await;
                }
                return;
            }
            StopAnswer::Finishing => (
                RejectionKind::TurnFinishing,
                "the driver has returned and the turn is finishing",
            ),
            StopAnswer::Idle
                if thread
                    .as_ref()
                    .is_some_and(|id| !self.threads.contains_key(id)) =>
            {
                (RejectionKind::ThreadNotFound, "the thread does not exist")
            }
            StopAnswer::Idle => (RejectionKind::NoTurnRunning, "no turn is running"),
        };
        self.reject(thread, request, Rejection(kind, detail.into()))
            .await;
    }

    async fn refresh_discovery(&mut self) {
        if self.discovery.enabled() {
            self.discovery.start();
        } else {
            self.publish(EngineEvent::DiscoveryFinished {
                result: DiscoveryResult::Disabled,
            })
            .await;
        }
    }

    async fn forward(
        &mut self,
        thread: ThreadId,
        request: Option<RequestId>,
        action: ThreadAction,
    ) {
        self.route(
            thread,
            ThreadCommand {
                action,
                request,
                stop: None,
            },
        )
        .await;
    }

    async fn list(&self, request: RequestId, include_archived: bool) {
        if let Err(error) = self.store.list(request, include_archived).await {
            self.reject(
                None,
                Some(request),
                Rejection(error.kind, format!("could not list threads: {error}")),
            )
            .await;
        }
    }

    async fn delete(&mut self, thread: &ThreadId) -> Result<(), Rejection> {
        // Flush prompts already routed to this subtree. The writer then checks
        // for live turns in the same transaction as the deletion.
        let subtree = self.store.subtree(thread).await?;
        self.fence(&subtree).await;
        for deleted in self.store.delete(thread).await? {
            self.threads.remove(&deleted);
            self.modes.remove(&deleted);
            self.delegation.roots.remove(&deleted);
            self.delegation.active.remove(&deleted);
            self.delegation.ready.remove(&deleted);
        }
        Ok(())
    }

    async fn fence(&self, threads: &[ThreadId]) {
        let fences: Vec<_> = threads
            .iter()
            .filter_map(|id| {
                let inbox = self.threads.get(id)?.as_ref()?;
                let (done, fence) = oneshot::channel();
                inbox.send(ThreadAction::Fence(done).into()).ok()?;
                Some(fence)
            })
            .collect();
        for fence in fences {
            let _ = fence.await;
        }
    }
}
