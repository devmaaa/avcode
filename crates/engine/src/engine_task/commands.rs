//! Routes the app's commands and applies changes to the thread tree.

use avcode_events::{
    Command, DiscoveryResult, EngineEvent, RejectionKind, ReplayPage, RequestId, Seq, ThreadId,
};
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
        if let Some(incoming) = self.defer_while_preparing(incoming).await {
            self.handle_ready(incoming).await;
        }
    }

    pub(super) async fn handle_ready(&mut self, incoming: Incoming) {
        let requestless = incoming.command.request_id().is_none();
        self.dispatch_incoming(incoming).await;
        if requestless {
            self.events.release_admission(None);
        }
    }

    async fn dispatch_incoming(&mut self, incoming: Incoming) {
        let Incoming {
            command,
            turn,
            stop_answer,
            start_id,
            #[cfg(any(test, feature = "test-support"))]
            fixture_permission,
        } = incoming;
        #[cfg(any(test, feature = "test-support"))]
        if fixture_permission {
            return self.fixture_permission(command).await;
        }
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
                let result = self.delete(&thread).await;
                return self.complete_change(thread, request, result).await;
            }
            Command::RebindWorkingFolder {
                thread,
                working_directory,
                request,
            } => {
                let result = self
                    .rebind_working_folder(&thread, &working_directory)
                    .await;
                return self.complete_change(thread, request, result).await;
            }
            Command::SetModelChoice {
                thread,
                choice,
                request,
            } => return self.set_model_choice(thread, choice, request).await,
            Command::ListHarnessCatalogues { request } => {
                return self.list_catalogues(request).await;
            }
            command => {
                return self
                    .dispatch_turn_command(command, turn, stop_answer, start_id)
                    .await;
            }
        };
        let result = self.change_thread(&thread, change).await;
        self.complete_change(thread, request, result).await;
    }

    async fn complete_change(
        &self,
        thread: ThreadId,
        request: Option<RequestId>,
        result: Result<(), Rejection>,
    ) {
        match result {
            Ok(()) => self.events.complete_command(request),
            Err(error) => self.reject(Some(thread), request, error).await,
        }
    }

    async fn change_thread(
        &mut self,
        thread: &ThreadId,
        change: ThreadChange,
    ) -> Result<(), Rejection> {
        if let ThreadChange::Rename(title) = &change
            && !avcode_events::title_fits(title.trim())
        {
            let limit = avcode_events::MAX_THREAD_TITLE_CHARS;
            let reason = format!("a thread title can be at most {limit} characters long");
            return Err(Rejection(RejectionKind::TitleTooLong, reason));
        }
        let archive = match &change {
            ThreadChange::Archive(archived) => Some(*archived),
            _ => None,
        };
        if archive == Some(true) && self.preparation.has_pending() {
            self.cancel_subtree_preparations(
                thread,
                "the command was cancelled by an archive request",
            )
            .await?;
        }
        let changed = self.store.change(thread, change, now_ms()).await?;
        match archive {
            Some(true) => self.archived.extend(changed),
            Some(false) => {
                for id in changed {
                    self.archived.remove(&id);
                    if self.delegation.roots.contains_key(&id) {
                        self.delegation.ready.insert(id);
                    }
                }
            }
            None => {}
        }
        Ok(())
    }

    async fn dispatch_turn_command(
        &mut self,
        command: Command,
        turn: Option<TurnStop>,
        stop_answer: StopAnswer,
        start_id: Option<ThreadId>,
    ) {
        match command {
            Command::StartThread {
                request,
                driver,
                parent,
                working_directory,
                permission_mode,
                initial_prompt,
                choice,
            } => {
                let start = ThreadStart {
                    request,
                    id: start_id,
                    driver,
                    parent,
                    working_directory,
                    permission_mode,
                    initial_prompt,
                    choice,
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
            command => self.dispatch_thread_command(command).await,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    async fn fixture_permission(&mut self, command: Command) {
        if let Command::AnswerPermission {
            thread,
            id,
            outcome,
            reviewed_through,
            request,
        } = command
        {
            self.forward(
                thread,
                request,
                ThreadAction::AnswerPermission {
                    id,
                    outcome,
                    reviewed_through,
                    fixture_permission: true,
                },
            )
            .await;
        }
    }

    async fn dispatch_thread_command(&mut self, command: Command) {
        match command {
            Command::AnswerPermission {
                thread,
                id,
                outcome,
                reviewed_through,
                request,
            } => {
                self.forward(
                    thread,
                    request,
                    ThreadAction::AnswerPermission {
                        id,
                        outcome,
                        reviewed_through,
                        #[cfg(any(test, feature = "test-support"))]
                        fixture_permission: false,
                    },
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
                page,
                request,
            } => self.replay_thread(thread, after, page, request).await,
            Command::ReadPermissionReview {
                thread,
                id,
                seq,
                request,
            } => {
                self.forward(
                    thread,
                    Some(request),
                    ThreadAction::ReadPermissionReview { id, seq },
                )
                .await;
            }
            Command::ReadToolContent {
                thread,
                seq,
                request,
            } => self.read_tool_content(thread, seq, request).await,
            Command::SetPermissionMode {
                thread,
                mode,
                request,
            } => {
                self.forward(thread, request, ThreadAction::SetPermissionMode(mode))
                    .await;
            }
            Command::DiscoverHarnesses => self.refresh_discovery().await,
            Command::SetHarnessPin {
                harness,
                executable,
            } => self.discovery.pin(harness, executable),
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

    async fn replay_thread(
        &mut self,
        thread: ThreadId,
        after: Option<Seq>,
        range: Option<ReplayPage>,
        request: Option<RequestId>,
    ) {
        let Some(range) = range else {
            self.forward(thread, request, ThreadAction::Replay { after })
                .await;
            return;
        };
        if self.preparation.active()
            && let Some(reader) = &self.preparation.reader
            && reader.replay(&thread, after, range, request).await.is_ok()
        {
            return;
        }
        if let Err(error) = self.store.replay_page(&thread, after, range, request).await {
            self.reject(Some(thread), request, error.into()).await;
        }
    }

    async fn read_tool_content(&self, thread: ThreadId, seq: Seq, request: RequestId) {
        if let Err(error) = self.store.read_tool_content(&thread, seq, request).await {
            self.reject(Some(thread), Some(request), error.into()).await;
        }
    }

    async fn prompt_or_reject(
        &mut self,
        thread: ThreadId,
        request: Option<RequestId>,
        text: String,
        turn: Option<TurnStop>,
    ) {
        if self.archived.contains(&thread) {
            self.reject(
                Some(thread),
                request,
                Rejection(
                    RejectionKind::ThreadArchived,
                    "Restore this thread from Archive to send another message.".into(),
                ),
            )
            .await;
            return;
        }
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
        if answer == StopAnswer::Idle && self.threads.contains_key(&thread) {
            self.forward(thread, request, ThreadAction::StopBackground)
                .await;
            return;
        }
        self.report_stop(Some(thread.clone()), request, answer)
            .await;
        self.cancel_preparing_prompt(&thread).await;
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

    pub(super) async fn forward(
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
        } else if self.preparation.has_notice() {
            self.publish_preparations().await;
        }
    }

    async fn delete(&mut self, thread: &ThreadId) -> Result<(), Rejection> {
        let subtree = self
            .cancel_subtree_preparations(thread, "the command was cancelled by a deletion request")
            .await?;
        // Flush prompts already routed to this subtree. The writer then checks
        // for live turns in the same transaction as the deletion.
        self.fence(&subtree).await;
        for deleted in self.store.delete(thread).await? {
            self.threads.remove(&deleted);
            self.archived.remove(&deleted);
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
