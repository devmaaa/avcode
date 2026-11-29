//! One task per thread. It owns the thread's log and its driver session, and
//! is the only code that touches either.
//!
//! Every thread event goes through [`ThreadState::record`]: it gets the next
//! sequence number, is appended to the log, and only then is published.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use avcode_events::{
    EngineEvent, PermissionId, PermissionOption, PermissionOutcome, Seq, StopReason, ThreadEvent,
    ThreadId, ThreadLogEntry,
};
use tokio::sync::{mpsc, oneshot, watch};

use crate::driver::{DriverError, DriverSession, Prompt, Turn, TurnOutput};
use crate::thread_log::ThreadLog;

/// What the engine task forwards to a thread task.
#[derive(Debug)]
pub(crate) enum ThreadCommand {
    Prompt {
        text: String,
    },
    Cancel,
    AnswerPermission {
        id: PermissionId,
        outcome: PermissionOutcome,
    },
    Replay {
        after: Option<Seq>,
    },
}

pub(crate) struct ThreadTask {
    session: Box<dyn DriverSession>,
    inbox: mpsc::UnboundedReceiver<ThreadCommand>,
    state: ThreadState,
}

/// Everything of a thread task except its driver session, so that a running
/// turn can borrow the session while commands are still handled.
struct ThreadState {
    id: ThreadId,
    log: Box<dyn ThreadLog>,
    next_seq: Seq,
    events: mpsc::UnboundedSender<EngineEvent>,
    /// Permission requests of the running turn that wait for an answer, in
    /// the order they were asked.
    pending: Vec<(PermissionId, PendingPermission)>,
    cancel_grace: Duration,
}

struct PendingPermission {
    options: Vec<PermissionOption>,
    reply: oneshot::Sender<PermissionOutcome>,
}

/// How the select loop of a running turn ended.
enum TurnExit {
    Returned(Result<StopReason, DriverError>),
    /// Cancelled, and the driver did not return within the grace period.
    ForcedStop,
    /// The engine is shutting down.
    EngineGone,
}

impl ThreadTask {
    pub(crate) fn new(
        id: ThreadId,
        session: Box<dyn DriverSession>,
        log: Box<dyn ThreadLog>,
        inbox: mpsc::UnboundedReceiver<ThreadCommand>,
        events: mpsc::UnboundedSender<EngineEvent>,
        cancel_grace: Duration,
    ) -> Self {
        let next_seq = log.last_seq().map_or(Seq::FIRST, Seq::next);
        Self {
            session,
            inbox,
            state: ThreadState {
                id,
                log,
                next_seq,
                events,
                pending: Vec::new(),
                cancel_grace,
            },
        }
    }

    pub(crate) async fn run(mut self) {
        while let Some(command) = self.inbox.recv().await {
            match command {
                ThreadCommand::Prompt { text } => {
                    if !self.run_turn(text).await {
                        break;
                    }
                }
                ThreadCommand::Cancel => self.state.reject("no turn is running"),
                ThreadCommand::AnswerPermission { .. } => {
                    self.state.reject("no permission request is waiting");
                }
                ThreadCommand::Replay { after } => self.state.replay(after),
            }
        }
        log::debug!("thread {} stopped", self.state.id);
    }

    /// Runs one turn to its end. Returns false if the engine is shutting down.
    async fn run_turn(&mut self, text: String) -> bool {
        let Self {
            session,
            inbox,
            state,
        } = self;

        state.record(ThreadEvent::UserMessage { text: text.clone() });

        let (output_tx, mut output) = mpsc::unbounded_channel();
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let mut turn = session.run_turn(Prompt { text }, Turn::new(output_tx, cancel_rx));
        let mut force_stop_at: Option<tokio::time::Instant> = None;

        let exit = loop {
            tokio::select! {
                // Driver output first, so that everything a driver said before
                // returning is recorded before its turn end.
                biased;
                Some(out) = output.recv() => {
                    state.handle_output(out);
                    if force_stop_at.is_some() {
                        // Asked after the cancel: nobody will answer it.
                        state.resolve_pending();
                    }
                }
                result = &mut turn => break TurnExit::Returned(result),
                command = inbox.recv() => match command {
                    None => break TurnExit::EngineGone,
                    Some(ThreadCommand::Prompt { .. }) => state.reject("a turn is already running"),
                    Some(ThreadCommand::Cancel) => {
                        if force_stop_at.is_none() {
                            state.resolve_pending();
                            cancel_tx.send_replace(true);
                            force_stop_at = Some(tokio::time::Instant::now() + state.cancel_grace);
                        }
                    }
                    Some(ThreadCommand::AnswerPermission { id, outcome }) => state.answer(id, outcome),
                    Some(ThreadCommand::Replay { after }) => state.replay(after),
                },
                () = sleep_until(force_stop_at) => break TurnExit::ForcedStop,
            }
        };
        drop(turn);

        // Whatever the driver sent before its future finished or was dropped.
        while let Ok(out) = output.try_recv() {
            state.handle_output(out);
        }
        state.resolve_pending();

        let engine_alive = !matches!(exit, TurnExit::EngineGone);
        let (reason, detail) = match exit {
            TurnExit::Returned(Ok(reason)) => (reason, None),
            TurnExit::Returned(Err(error)) => (StopReason::Failed, Some(error.to_string())),
            TurnExit::ForcedStop => {
                log::warn!(
                    "thread {}: the driver did not stop within {:?} of a cancel",
                    state.id,
                    state.cancel_grace
                );
                (
                    StopReason::Cancelled,
                    Some("the driver did not stop in time and was stopped by the engine".into()),
                )
            }
            TurnExit::EngineGone => (StopReason::Cancelled, Some("avcode is shutting down".into())),
        };
        state.record(ThreadEvent::TurnEnd { reason, detail });
        engine_alive
    }
}

async fn sleep_until(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

impl ThreadState {
    /// Numbers an event, appends it to the log, then publishes it.
    fn record(&mut self, event: ThreadEvent) -> Seq {
        let seq = self.next_seq;
        let entry = ThreadLogEntry {
            seq,
            time_ms: now_ms(),
            event,
        };
        if let Err(error) = self.log.append(&entry) {
            // The event is still published, so the person sees what happened;
            // the thread will not be able to replay it.
            log::error!("thread {}: could not append event {seq}: {error}", self.id);
        }
        self.next_seq = seq.next();
        self.publish(EngineEvent::Thread {
            thread: self.id.clone(),
            entry,
        });
        seq
    }

    fn publish(&self, event: EngineEvent) {
        // An error means the app has gone; there is nobody left to tell.
        let _ = self.events.send(event);
    }

    fn reject(&self, reason: &str) {
        self.publish(EngineEvent::CommandRejected {
            thread: Some(self.id.clone()),
            request: None,
            reason: reason.to_owned(),
        });
    }

    fn handle_output(&mut self, output: TurnOutput) {
        match output {
            TurnOutput::Event(
                event @ (ThreadEvent::UserMessage { .. }
                | ThreadEvent::PermissionRequest { .. }
                | ThreadEvent::PermissionResolved { .. }
                | ThreadEvent::TurnEnd { .. }),
            ) => {
                log::warn!(
                    "thread {}: a driver may not write {event:?}; dropped",
                    self.id
                );
            }
            TurnOutput::Event(event) => {
                self.record(event);
            }
            TurnOutput::Permission {
                tool_call,
                options,
                reply,
            } => {
                // The request's own sequence number makes its id unique within
                // the thread for good, across restarts included.
                let id = PermissionId::new(format!("p{}", self.next_seq));
                self.record(ThreadEvent::PermissionRequest {
                    id: id.clone(),
                    tool_call,
                    options: options.clone(),
                });
                self.pending.push((id, PendingPermission { options, reply }));
            }
        }
    }

    fn answer(&mut self, id: PermissionId, outcome: PermissionOutcome) {
        let Some(index) = self.pending.iter().position(|(waiting, _)| *waiting == id) else {
            self.reject("no such permission request is waiting");
            return;
        };
        if let PermissionOutcome::Selected { option } = &outcome
            && !self.pending[index].1.options.iter().any(|offered| &offered.id == option)
        {
            self.reject("that option was not offered");
            return;
        }
        let (id, pending) = self.pending.remove(index);
        self.resolve(id, pending, outcome);
    }

    /// Resolves every waiting permission request as cancelled, as ACP asks of
    /// a client that cancels a turn.
    fn resolve_pending(&mut self) {
        for (id, pending) in std::mem::take(&mut self.pending) {
            self.resolve(id, pending, PermissionOutcome::Cancelled);
        }
    }

    fn resolve(&mut self, id: PermissionId, pending: PendingPermission, outcome: PermissionOutcome) {
        self.record(ThreadEvent::PermissionResolved {
            id,
            outcome: outcome.clone(),
        });
        // The driver may have stopped waiting; then nobody needs the answer.
        let _ = pending.reply.send(outcome);
    }

    fn replay(&self, after: Option<Seq>) {
        match self.log.read_after(after) {
            Ok(entries) => self.publish(EngineEvent::ThreadReplay {
                thread: self.id.clone(),
                entries,
            }),
            Err(error) => self.reject(&format!("could not read the thread log: {error}")),
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::driver::BoxFuture;
    use crate::thread_log::MemoryLog;

    /// A session that ignores cancellation, as a hung harness would.
    struct Stubborn;

    impl DriverSession for Stubborn {
        fn run_turn(
            &mut self,
            _prompt: Prompt,
            turn: Turn,
        ) -> BoxFuture<'_, Result<StopReason, DriverError>> {
            Box::pin(async move {
                turn.emit(ThreadEvent::MessageChunk {
                    text: "working".into(),
                });
                std::future::pending().await
            })
        }
    }

    /// A session that tries to write events reserved for the thread task.
    struct Overreaching;

    impl DriverSession for Overreaching {
        fn run_turn(
            &mut self,
            _prompt: Prompt,
            turn: Turn,
        ) -> BoxFuture<'_, Result<StopReason, DriverError>> {
            Box::pin(async move {
                turn.emit(ThreadEvent::TurnEnd {
                    reason: StopReason::Completed,
                    detail: None,
                });
                turn.emit(ThreadEvent::MessageChunk { text: "hi".into() });
                Err(DriverError::new("harness exited"))
            })
        }
    }

    fn spawn(
        session: Box<dyn DriverSession>,
    ) -> (
        mpsc::UnboundedSender<ThreadCommand>,
        mpsc::UnboundedReceiver<EngineEvent>,
    ) {
        let (commands, inbox) = mpsc::unbounded_channel();
        let (events_tx, events) = mpsc::unbounded_channel();
        let task = ThreadTask::new(
            ThreadId::new("t"),
            session,
            Box::new(MemoryLog::default()),
            inbox,
            events_tx,
            Duration::from_millis(50),
        );
        tokio::spawn(task.run());
        (commands, events)
    }

    async fn next_thread_event(events: &mut mpsc::UnboundedReceiver<EngineEvent>) -> ThreadEvent {
        loop {
            let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
                .await
                .expect("an event in time")
                .expect("the thread task is alive");
            if let EngineEvent::Thread { entry, .. } = event {
                return entry.event;
            }
        }
    }

    #[tokio::test]
    async fn a_driver_that_ignores_cancel_is_stopped_after_the_grace_period() {
        let (commands, mut events) = spawn(Box::new(Stubborn));
        commands
            .send(ThreadCommand::Prompt { text: "go".into() })
            .unwrap();
        assert!(matches!(next_thread_event(&mut events).await, ThreadEvent::UserMessage { .. }));
        assert!(matches!(next_thread_event(&mut events).await, ThreadEvent::MessageChunk { .. }));

        commands.send(ThreadCommand::Cancel).unwrap();
        let ThreadEvent::TurnEnd { reason, detail } = next_thread_event(&mut events).await else {
            panic!("expected the turn to end");
        };
        assert_eq!(reason, StopReason::Cancelled);
        assert!(detail.is_some());

        // The thread takes the next prompt.
        commands
            .send(ThreadCommand::Prompt { text: "again".into() })
            .unwrap();
        assert!(matches!(next_thread_event(&mut events).await, ThreadEvent::UserMessage { .. }));
    }

    #[tokio::test]
    async fn reserved_events_from_a_driver_are_dropped_and_errors_fail_the_turn() {
        let (commands, mut events) = spawn(Box::new(Overreaching));
        commands
            .send(ThreadCommand::Prompt { text: "go".into() })
            .unwrap();
        assert!(matches!(next_thread_event(&mut events).await, ThreadEvent::UserMessage { .. }));
        assert_eq!(
            next_thread_event(&mut events).await,
            ThreadEvent::MessageChunk { text: "hi".into() }
        );
        assert_eq!(
            next_thread_event(&mut events).await,
            ThreadEvent::TurnEnd {
                reason: StopReason::Failed,
                detail: Some("harness exited".into()),
            }
        );
    }
}
