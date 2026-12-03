//! Queues commands for saved threads while the writer prepares their control facts.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use avcode_events::{Command, EngineEvent, RejectionKind, StopOrigin, ThreadId};
use tokio::sync::{Semaphore, watch};
use tokio::task::{AbortHandle, Id, JoinSet};
use tokio::time::Instant;

use crate::thread_log::LogError;
use crate::thread_store::{PREPARATION_HEAD_START, PreparationProgress, ReplayReader, ThreadStore};
use crate::turn_stop::Incoming;

use super::{EngineTask, Rejection};

const NOTICE_DELAY: Duration = Duration::from_millis(150);

pub(super) struct Preparations {
    pending: HashMap<ThreadId, Pending>,
    pub(super) ready: VecDeque<ThreadId>,
    pub(super) tasks: JoinSet<(ThreadId, Result<(), LogError>)>,
    writer: Arc<Semaphore>,
    slices_paused: watch::Sender<bool>,
    pub(super) reader: Option<ReplayReader>,
}

struct Pending {
    commands: VecDeque<Incoming>,
    automatic_wake: bool,
    state: State,
}

enum State {
    Scanning {
        task: AbortHandle,
        cancelled: Arc<AtomicBool>,
        deadline: Option<Instant>,
    },
    Ready(Result<(), LogError>),
}

impl State {
    fn is_scanning(&self) -> bool {
        matches!(self, Self::Scanning { .. })
    }

    fn has_notice(&self) -> bool {
        matches!(self, Self::Scanning { deadline: None, .. })
    }

    fn deadline(&self) -> Option<Instant> {
        match self {
            Self::Scanning { deadline, .. } => *deadline,
            Self::Ready(_) => None,
        }
    }

    fn abort(&self) {
        if let Self::Scanning {
            task, cancelled, ..
        } = self
        {
            cancelled.store(true, Ordering::Release);
            task.abort();
        }
    }
}

impl Default for Preparations {
    fn default() -> Self {
        Self {
            pending: HashMap::new(),
            ready: VecDeque::new(),
            tasks: JoinSet::new(),
            writer: Arc::new(Semaphore::new(1)),
            slices_paused: watch::channel(false).0,
            reader: None,
        }
    }
}

impl Preparations {
    pub(super) fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    pub(super) fn active(&self) -> bool {
        self.pending.values().any(|job| job.state.is_scanning())
    }

    pub(super) fn has_notice(&self) -> bool {
        self.pending.values().any(|job| job.state.has_notice())
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.pending
            .values()
            .filter_map(|job| job.state.deadline())
            .min()
    }
}

impl EngineTask {
    pub(super) async fn defer_while_preparing(&mut self, incoming: Incoming) -> Option<Incoming> {
        let Some((thread, needs_facts)) = preparation_target(&incoming.command) else {
            return Some(incoming);
        };
        let thread = thread.clone();
        if self.archived.contains(&thread) && matches!(incoming.command, Command::SendPrompt { .. })
        {
            return Some(incoming);
        }
        if needs_facts
            && !self.preparation.pending.contains_key(&thread)
            && let Err(failure) = self.ensure_preparation(&thread).await
        {
            self.reject_deferred(&thread, incoming, failure).await;
            return None;
        }
        match self.preparation.pending.get_mut(&thread) {
            Some(pending) => {
                pending.commands.push_back(incoming);
                None
            }
            None => Some(incoming),
        }
    }

    async fn ensure_preparation(&mut self, thread: &ThreadId) -> Result<bool, Rejection> {
        if self.preparation.pending.contains_key(thread) {
            return Ok(true);
        }
        let Some(task) = self.threads.get(thread) else {
            return Ok(false);
        };
        if !self.store.is_durable()
            || task.as_ref().is_some_and(|task| !task.is_closed())
            || self.store.control_if_ready(thread).await?.is_some()
        {
            return Ok(false);
        }
        if self.preparation.reader.is_none() {
            self.preparation.reader = self.store.replay_reader(self.events.clone());
        }
        let (id, store, writer) = (
            thread.clone(),
            self.store.clone(),
            self.preparation.writer.clone(),
        );
        let mut paused = self.preparation.slices_paused.subscribe();
        let cancelled = Arc::new(AtomicBool::new(false));
        let job_cancelled = cancelled.clone();
        let task = self.preparation.tasks.spawn(async move {
            let result = prepare(&store, &writer, &mut paused, &job_cancelled, &id).await;
            (id, result)
        });
        self.preparation.pending.insert(
            thread.clone(),
            Pending {
                commands: VecDeque::new(),
                automatic_wake: false,
                state: State::Scanning {
                    task,
                    cancelled,
                    deadline: Some(Instant::now() + NOTICE_DELAY),
                },
            },
        );
        Ok(true)
    }

    pub(super) async fn defer_automatic_wake(
        &mut self,
        thread: &ThreadId,
    ) -> Result<bool, Rejection> {
        let deferred = self.ensure_preparation(thread).await?;
        if let Some(pending) = self.preparation.pending.get_mut(thread) {
            pending.automatic_wake = true;
        }
        Ok(deferred)
    }

    pub(super) async fn show_preparations(&mut self) {
        let now = Instant::now();
        for pending in self.preparation.pending.values_mut() {
            if let State::Scanning { deadline, .. } = &mut pending.state
                && deadline.is_some_and(|deadline| deadline <= now)
            {
                *deadline = None;
            }
        }
        self.publish_preparations().await;
    }

    pub(super) async fn publish_preparations(&self) {
        let mut threads: Vec<_> = self
            .preparation
            .pending
            .iter()
            .filter(|(_, pending)| pending.state.has_notice())
            .map(|(thread, _)| thread.clone())
            .collect();
        threads.sort_unstable_by(|left, right| left.as_str().cmp(right.as_str()));
        self.publish(EngineEvent::ThreadPreparation { threads })
            .await;
    }

    pub(super) async fn cancel_preparing_prompt(&mut self, thread: &ThreadId) {
        let Some(pending) = self.preparation.pending.get_mut(thread) else {
            return;
        };
        let Some(position) = pending.commands.iter().position(stopped_prompt) else {
            return;
        };
        let command = pending.commands.remove(position);
        if pending.commands.is_empty()
            && !pending.automatic_wake
            && let Some(pending) = self.preparation.pending.remove(thread)
        {
            pending.state.abort();
            self.preparation.ready.retain(|id| id != thread);
            if pending.state.has_notice() {
                self.publish_preparations().await;
            }
        }
        if let Some(command) = command {
            self.reject_deferred(thread, command, stopped()).await;
        }
    }

    pub(super) async fn cancel_preparing_subtree(&mut self, threads: &[ThreadId]) {
        for thread in threads {
            if let Some(pending) = self.preparation.pending.get(thread) {
                for incoming in &pending.commands {
                    if matches!(&incoming.command, Command::SendPrompt { .. })
                        && let Some(turn) = &incoming.turn
                    {
                        turn.stop(StopOrigin::SubtreeStop);
                    }
                }
            }
            self.cancel_preparing_prompt(thread).await;
        }
    }

    pub(super) async fn preparation_finished(
        &mut self,
        task: Id,
        thread: ThreadId,
        result: Result<(), LogError>,
    ) {
        let Some(pending) = self.preparation.pending.get_mut(&thread) else {
            return;
        };
        if !matches!(&pending.state, State::Scanning { task: running, .. } if running.id() == task)
        {
            return;
        }
        let had_notice = pending.state.has_notice();
        pending.state = State::Ready(result);
        self.preparation.ready.push_back(thread);
        if had_notice {
            self.publish_preparations().await;
        }
    }

    pub(super) async fn dispatch_prepared(&mut self) {
        let Some(thread) = self.preparation.ready.pop_front() else {
            return;
        };
        let Some(pending) = self.preparation.pending.get_mut(&thread) else {
            return;
        };
        let State::Ready(result) = &pending.state else {
            return;
        };
        let command = pending.commands.pop_front();
        let result = result.clone();
        if pending.commands.is_empty() {
            if pending.automatic_wake && result.is_ok() {
                self.delegation.ready.insert(thread.clone());
            }
            self.preparation.pending.remove(&thread);
        } else {
            self.preparation.ready.push_back(thread.clone());
        }
        let Some(command) = command else {
            return;
        };
        if stopped_prompt(&command) {
            self.reject_deferred(&thread, command, stopped()).await;
        } else if let Err(error) = result {
            self.reject_deferred(
                &thread,
                command,
                Rejection(error.kind, format!("could not prepare the thread: {error}")),
            )
            .await;
        } else {
            self.handle_ready(command).await;
        }
    }

    pub(super) async fn cancel_subtree_preparations(
        &mut self,
        root: &ThreadId,
        reason: &str,
    ) -> Result<Vec<ThreadId>, LogError> {
        if !self.preparation.has_pending() {
            return self.store.subtree(root).await;
        }
        // Keep an in-flight slice intact. Pause new slices while the writer
        // identifies the subtree, including when only a descendant is preparing.
        self.preparation.slices_paused.send_replace(true);
        let subtree = self.store.subtree(root).await;
        let affected = subtree.as_deref().unwrap_or(std::slice::from_ref(root));
        self.cancel_preparations(affected, reason).await;
        self.preparation.slices_paused.send_replace(false);
        subtree
    }

    async fn cancel_preparations(&mut self, threads: &[ThreadId], reason: &str) {
        let mut had_notice = false;
        for thread in threads {
            let Some(pending) = self.preparation.pending.remove(thread) else {
                continue;
            };
            pending.state.abort();
            had_notice |= pending.state.has_notice();
            for command in pending.commands {
                let failure = match command.command {
                    Command::SendPrompt { .. }
                    | Command::StartThread {
                        initial_prompt: Some(_),
                        ..
                    } => stopped(),
                    _ => Rejection(RejectionKind::Other, reason.into()),
                };
                self.reject_deferred(thread, command, failure).await;
            }
        }
        self.preparation
            .ready
            .retain(|id| self.preparation.pending.contains_key(id));
        if had_notice {
            self.publish_preparations().await;
        }
    }

    async fn reject_deferred(&self, thread: &ThreadId, incoming: Incoming, failure: Rejection) {
        let request = incoming.command.request_id();
        drop(incoming);
        self.reject(Some(thread.clone()), request, failure).await;
        if request.is_none() {
            self.events.release_admission(None);
        }
    }
}

fn preparation_target(command: &Command) -> Option<(&ThreadId, bool)> {
    match command {
        Command::SendPrompt { thread, .. }
        | Command::SetPermissionMode { thread, .. }
        | Command::SetModelChoice { thread, .. }
        | Command::RebindWorkingFolder { thread, .. }
        | Command::ReplayThread {
            thread, page: None, ..
        } => Some((thread, true)),
        Command::DeliverDelegationResults { parent, .. } => Some((parent, true)),
        Command::RenameThread { thread, .. }
        | Command::SetThreadPinned { thread, .. }
        | Command::SetThreadArchived {
            thread,
            archived: false,
            ..
        }
        | Command::MarkThreadRead { thread, .. }
        | Command::MarkThreadUnread { thread, .. }
        | Command::ReplayThread { thread, .. }
        | Command::ReadToolContent { thread, .. } => Some((thread, false)),
        Command::StartThread {
            parent: Some(parent),
            ..
        } => Some((parent, false)),
        // An unopened task has no waiting driver requests. Answering or
        // refusing one must take the ordinary "no longer waiting" route.
        _ => None,
    }
}

fn stopped_prompt(incoming: &Incoming) -> bool {
    matches!(incoming.command, Command::SendPrompt { .. })
        && incoming.turn.as_ref().is_some_and(|turn| turn.cancelled())
}

fn stopped() -> Rejection {
    Rejection(
        RejectionKind::PromptStopped,
        "the prompt was stopped before it was sent".into(),
    )
}

async fn prepare(
    store: &ThreadStore,
    writer: &Semaphore,
    paused: &mut watch::Receiver<bool>,
    cancelled: &AtomicBool,
    thread: &ThreadId,
) -> Result<(), LogError> {
    let mut locked_since = None;
    loop {
        let permit = writer
            .acquire()
            .await
            .map_err(|_| LogError::new("the store closed"))?;
        if *paused.borrow() {
            drop(permit);
            paused
                .wait_for(|paused| !*paused)
                .await
                .map_err(|_| LogError::new("the engine stopped"))?;
            continue;
        }
        // Aborting a task can race a poll that already holds the permit.
        if cancelled.load(Ordering::Acquire) {
            return Ok(());
        }
        let progress = store.prepare_slice(thread).await?;
        drop(permit);
        match progress {
            PreparationProgress::Ready => return Ok(()),
            PreparationProgress::More => locked_since = None,
            PreparationProgress::Yielded => tokio::time::sleep(PREPARATION_HEAD_START).await,
            PreparationProgress::Locked => {
                let since = locked_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= Duration::from_secs(2) {
                    return Err(LogError::new("the thread database is locked"));
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }
}
