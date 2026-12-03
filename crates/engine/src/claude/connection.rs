//! Runs Claude's stdout router for the lifetime of the process, even when the
//! thread task is not running a turn.

mod activity;
pub(super) mod reports;
mod routing;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use serde_json::Value;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use uuid::Uuid;

use super::Mode;
use super::correlation::Correlation;
use super::error::Error;
use super::mode::StartupMode;
use super::protocol;
use crate::driver::{Turn, reply_wait::ReplyWait};
use crate::harness_process::{Input, Process, ProcessError, Reader};
use routing::{RouteStatus, Router};

pub(super) const CONTROL_WAIT: Duration = Duration::from_secs(5);
const QUEUE: usize = 16;

#[derive(Debug)]
pub(super) struct Connection {
    mode: watch::Sender<Mode>,
    pub(super) process: Process,
    task: JoinHandle<()>,
    attach: mpsc::Sender<(Route, oneshot::Sender<()>)>,
    terminal: watch::Receiver<Option<Arc<ProcessError>>>,
    initialized: oneshot::Receiver<Option<Value>>,
    replies: watch::Receiver<Option<ControlReply>>,
    activity: watch::Receiver<()>,
    /// The model choice last sent to this process, accepted or not.
    pub(super) attempted: avcode_events::ModelChoice,
    pub(super) late: crate::late_frames::Receiver<LateOutput>,
}

/// The answer to a control request avcode sent: a mode or a model choice.
#[derive(Clone, Debug)]
pub(super) struct ControlReply {
    pub(super) id: String,
    pub(super) accepted: bool,
    mode: Option<String>,
    pub(super) error_code: Option<String>,
}

#[derive(Debug)]
struct Route {
    correlation: Correlation,
    writing: Arc<AtomicBool>,
    interrupt_id: String,
    early: routing::EarlyFrames,
    frames: mpsc::Sender<Frame>,
}

pub(super) struct RoutedPrompt {
    pub frames: mpsc::Receiver<Frame>,
    writing: Arc<AtomicBool>,
}

impl RoutedPrompt {
    pub(super) fn may_write(&self) {
        self.writing.store(true, Ordering::Release);
    }
}

pub(super) enum Frame {
    Output(Box<[u8]>),
    InterruptAck(bool),
    DidNotStart,
    PromptUncertain,
    EarlyOutputLost,
    SettingsNotApplied(&'static str),
    SessionNotice(&'static str),
    McpUnavailable,
    Started,
    SessionChanged(String),
    InitialMode(StartupMode),
    ReportedMode(Mode),
}

#[derive(Debug)]
pub(super) enum LateOutput {
    Wire(Value),
    Notice(&'static str),
    McpUnavailable,
    Continuation(activity::Continuation),
    ContinuationGap {
        task: Option<String>,
        overflow: bool,
    },
}

impl Connection {
    pub(super) fn new(
        process: Process,
        mut reader: Reader,
        mode: Mode,
        session_id: String,
        registration: Option<String>,
    ) -> Self {
        let (attach, mut attachments) = mpsc::channel::<(Route, oneshot::Sender<()>)>(1);
        let (failed, terminal) = watch::channel(None);
        let (initialize, initialized) = oneshot::channel();
        let (reply_sender, replies) = watch::channel(None);
        let (received, activity) = watch::channel(());
        let (mode, expected_mode) = watch::channel(mode);
        let (late_sender, late) = crate::late_frames::channel();
        let mut router = Router::new(
            process.input.clone(),
            initialize,
            reply_sender,
            session_id,
            expected_mode,
            late_sender,
        )
        .with_registration(registration);
        let task = tokio::spawn(async move {
            loop {
                let result = tokio::select! {
                    biased;
                    route = attachments.recv() => {
                        let Some((route, ready)) = route else { return };
                        router.attach(route).await;
                        let _ = ready.send(());
                        Ok(RouteStatus::Continue)
                    }
                    line = async {
                        reader.while_routing(router.idle_ready()).await;
                        reader.receive().await
                    } => match line {
                        Ok(line) => {
                            received.send_replace(());
                            reader.while_routing(router.line(&line)).await
                        },
                        Err(error) => Err(error),
                    },
                };
                if matches!(result, Ok(RouteStatus::Stop)) {
                    reader.stop().await;
                    return;
                }
                if let Err(error) = result {
                    if let ProcessError::Exit { stderr, .. } = &error {
                        // Stderr can contain file contents or login data; retain only
                        // its diagnostic category and size in the local log.
                        log::debug!(
                            "Claude Code exited with {} bytes of retained stderr",
                            stderr.text().len()
                        );
                    } else {
                        reader.stop().await;
                    }
                    failed.send_replace(Some(Arc::new(error)));
                    return;
                }
                tokio::task::yield_now().await;
            }
        });
        Self {
            mode,
            process,
            task,
            attach,
            terminal,
            initialized,
            replies,
            activity,
            attempted: avcode_events::ModelChoice::default(),
            late,
        }
    }

    /// Returns the initialize reply, which can list the harness's models.
    pub(super) async fn initialize(&mut self, turn: Option<&Turn>) -> Result<Value, Error> {
        self.send(protocol::initialize()).await?;
        match wait_for_reader(
            self.activity.clone(),
            turn,
            "Claude Code to initialize",
            &mut self.initialized,
        )
        .await
        {
            Some(Ok(Some(reply))) => Ok(reply),
            Some(Ok(None)) => Err(Error::InitializeRejected),
            Some(Err(_)) => Err(self.reader_error()),
            None => Err(Error::InitializeTimeout),
        }
    }

    pub(super) fn replies(&self) -> watch::Receiver<Option<ControlReply>> {
        self.replies.clone()
    }

    pub(super) fn is_closed(&self) -> bool {
        self.attach.is_closed() || self.terminal.borrow().is_some()
    }

    pub(super) fn mode(&self) -> Mode {
        *self.mode.borrow()
    }

    pub(super) fn remember_mode(&self, mode: Mode) {
        self.mode.send_replace(mode);
    }

    pub(super) async fn ensure_mode(&self, mode: Mode) -> Result<(), Error> {
        if self.mode() != mode {
            self.set_mode(mode).await?;
        }
        Ok(())
    }

    pub(super) async fn set_mode(&self, mode: Mode) -> Result<(), Error> {
        let _drop = self.late.allow_bounded_drop();
        self.set_mode_during(mode, None).await
    }

    pub(super) async fn set_mode_during(
        &self,
        mode: Mode,
        turn: Option<&Turn>,
    ) -> Result<(), Error> {
        let previous = self.mode.send_replace(mode);
        let result = self.confirm_mode(mode, turn).await;
        self.mode_result(result, previous)
    }

    pub(super) fn mode_timeout(&self, previous: Mode) -> Error {
        self.remember_mode(previous);
        Error::ModeTimeout
    }

    fn mode_result(&self, result: Result<(), Error>, previous: Mode) -> Result<(), Error> {
        match result {
            Err(Error::ModeNarrower(reported)) => self.remember_mode(reported),
            Err(_) => self.remember_mode(previous),
            Ok(()) => {}
        }
        result
    }

    async fn confirm_mode(&self, mode: Mode, turn: Option<&Turn>) -> Result<(), Error> {
        let id = format!("{}{}", protocol::MODE_ID_PREFIX, Uuid::new_v4());
        let mut replies = self.replies.clone();
        let message = protocol::set_permission_mode(&id, mode);
        let written = self
            .process
            .input
            .send_json_while_reading(
                &message,
                CONTROL_WAIT,
                turn.and_then(Turn::output_budget).as_ref(),
            )
            .await;
        if let Err(error) = written {
            return Err(self.explain_write(error).await);
        }
        let response = replies.wait_for(|reply| reply.as_ref().is_some_and(|reply| reply.id == id));
        // The live exchange owns its timer and observes routed frames.
        let reply = if turn.is_some() {
            response.await
        } else {
            wait_for_reader(self.activity.clone(), None, "", response)
                .await
                .ok_or(Error::ModeTimeout)?
        }
        .map_err(|_| self.reader_error())?;
        let reply = reply.as_ref().ok_or(Error::ModeTimeout)?;
        if !reply.accepted {
            return Err(Error::ModeRejected);
        }
        if let Some(reported) = &reply.mode {
            match Mode::reported(reported) {
                Some(reported) if reported == mode => {}
                Some(reported) if reported.0 < mode.0 => return Err(Error::ModeNarrower(reported)),
                _ => return Err(Error::ModeMismatch),
            }
        }
        Ok(())
    }

    pub(super) async fn route(&self, id: String) -> Result<RoutedPrompt, Error> {
        let (send, frames) = mpsc::channel(QUEUE);
        let writing = Arc::new(AtomicBool::new(false));
        let route = Route {
            writing: writing.clone(),
            interrupt_id: protocol::interrupt_id(&id),
            correlation: Correlation::new(id),
            early: routing::EarlyFrames::default(),
            frames: send,
        };
        let (ready, attached) = oneshot::channel();
        self.attach
            .send((route, ready))
            .await
            .map_err(|_| self.reader_error())?;
        attached.await.map_err(|_| self.reader_error())?;
        Ok(RoutedPrompt { frames, writing })
    }

    pub(super) fn reader_error(&self) -> Error {
        self.terminal
            .borrow()
            .clone()
            .map_or(Error::ReaderStopped, Error::Process)
    }

    pub(super) async fn send(&self, value: Value) -> Result<(), Error> {
        match send(&self.process.input, &value).await {
            Ok(()) => Ok(()),
            Err(error) => Err(self.explain_write(error).await),
        }
    }

    pub(super) async fn send_prompt(&self, value: Value, turn: &Turn) -> Result<(), Error> {
        match self
            .process
            .input
            .send_json_while_reading(&value, CONTROL_WAIT, turn.output_budget().as_ref())
            .await
        {
            Ok(()) => Ok(()),
            Err(error @ ProcessError::Write(_)) => {
                let unsent = matches!(&error, ProcessError::Write(write)
                    if !write.may_have_written && write.source.kind() == std::io::ErrorKind::BrokenPipe);
                let error = self.explain_write(error).await;
                Err(if unsent {
                    Error::PromptNotSent(Box::new(error))
                } else {
                    error
                })
            }
            Err(error) => Err(error.into()),
        }
    }

    async fn explain_write(&self, error: ProcessError) -> Error {
        if matches!(&error, ProcessError::Write(write)
            if !write.may_have_written && write.source.kind() == std::io::ErrorKind::BrokenPipe)
        {
            // A startup exit can close stdin before its diagnostic reaches
            // the reader. Let the reader collect it through EOF.
            let mut terminal = self.terminal.clone();
            let exit = tokio::time::timeout(CONTROL_WAIT, terminal.wait_for(Option::is_some)).await;
            if let Ok(Ok(error)) = exit {
                return error.clone().map_or(Error::ReaderStopped, Error::Process);
            }
        }
        error.into()
    }

    pub(super) async fn stop(&self) {
        self.process.stop().await;
    }
}

impl Connection {
    pub(super) fn activity(&self) -> watch::Receiver<()> {
        self.activity.clone()
    }
}

pub(super) async fn wait_for_reader<T>(
    mut activity: watch::Receiver<()>,
    turn: Option<&Turn>,
    label: &'static str,
    reply: impl Future<Output = T>,
) -> Option<T> {
    let mut wait = ReplyWait::new(turn, CONTROL_WAIT, label);
    tokio::pin!(reply);
    loop {
        tokio::select! {
            biased;
            response = &mut reply => return Some(response),
            Ok(()) = activity.changed() => wait.received(turn),
            () = wait.expires(turn) => return None,
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.process.stop_blocking();
        self.task.abort();
    }
}

async fn send(input: &Input, value: &Value) -> Result<(), ProcessError> {
    input.send_json(value, CONTROL_WAIT).await
}

#[cfg(all(test, unix))]
mod tests {
    use tokio::process::Command;

    use super::*;
    use crate::driver::{Turn, TurnOutput};
    use crate::harness_process::ProcessGroups;

    const TEST_TIMEOUT: Duration = Duration::from_secs(5);

    #[tokio::test]
    async fn a_wake_ending_before_start_has_no_acceptance_receipt() {
        for state in ["cancelled", "canceled", "failed", "completed"] {
            let mut command = Command::new("/bin/sh");
            command.args(["-c", r#"
                read -r initialize
                printf '%s\n' '{"type":"control_response","response":{"request_id":"avcode-initialize","subtype":"success","response":{"permissionMode":"default"}}}'
                read -r prompt
                printf '%s\n' '{"type":"command_lifecycle","command_uuid":"prompt-id","state":"queued"}'
                printf '{"type":"command_lifecycle","command_uuid":"prompt-id","state":"%s"}\n' "$1"
                read -r keep_open
            "#, "replay", state]);
            let (process, reader) =
                Process::spawn(&ProcessGroups::default(), &mut command).unwrap();
            let mode = avcode_events::PermissionMode::Ask;
            let mut connection =
                Connection::new(process, reader, Mode(mode), "session".into(), None);
            connection.initialize(None).await.unwrap();
            let route = connection.route("prompt-id".into()).await.unwrap();
            let (output, mut events) = mpsc::unbounded_channel();
            let (_cancel, cancel) = watch::channel(false);
            let turn = Turn::new(output, cancel, watch::channel(mode).1).with_wake_receipt(true);
            let running = tokio::spawn(async move {
                super::super::Exchange::new(
                    &connection,
                    &turn,
                    route,
                    crate::claude::translate::History::default(),
                    "prompt-id",
                    &mut "session".into(),
                )
                .run(protocol::prompt("Wake", "prompt-id"), true)
                .await
            });
            let Some(TurnOutput::PromptDispatched(saved)) =
                tokio::time::timeout(TEST_TIMEOUT, events.recv())
                    .await
                    .unwrap()
            else {
                panic!("expected a durable dispatch");
            };
            saved.send(true).unwrap();
            let error = tokio::time::timeout(TEST_TIMEOUT, running)
                .await
                .unwrap()
                .unwrap()
                .unwrap_err()
                .into_driver_error();
            let mut not_taken_up = false;
            while let Ok(event) = events.try_recv() {
                assert!(!matches!(event, TurnOutput::PromptAccepted), "{state}");
                not_taken_up |= matches!(event, TurnOutput::PromptNotTakenUp);
            }
            assert_eq!(not_taken_up, state != "completed", "{state}");
            let expected = if state == "completed" {
                "could not confirm"
            } else {
                "did not take up"
            };
            assert!(error.to_string().contains(expected), "{error}");
        }
    }

    #[tokio::test]
    async fn a_running_turn_stays_alive_through_an_entirely_silent_foreground_tool() {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", r#"
            read -r initialize
            printf '%s\n' '{"type":"control_response","response":{"request_id":"avcode-initialize","subtype":"success","response":{"permissionMode":"default"}}}'
            read -r prompt
            printf '%s\n' '{"type":"command_lifecycle","command_uuid":"prompt-id","state":"started"}'
            printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"Running tool."}]}}'
            read -r release
            printf '%s\n' '{"type":"result","subtype":"success"}'
        "#]);
        let (process, reader) = Process::spawn(&ProcessGroups::default(), &mut command).unwrap();
        let release = process.input.clone();
        let mode = avcode_events::PermissionMode::Ask;
        let mut connection =
            Connection::new(process, reader, Mode(mode), "session-id".into(), None);
        connection.initialize(None).await.unwrap();
        let frames = connection.route("prompt-id".into()).await.unwrap();
        let (output, mut events) = mpsc::unbounded_channel();
        let (_cancel, cancel) = watch::channel(false);
        let turn = Turn::new(output, cancel, watch::channel(mode).1).with_wake_receipt(true);

        let running = tokio::spawn(async move {
            super::super::Exchange::new(
                &connection,
                &turn,
                frames,
                crate::claude::translate::History::default(),
                "prompt-id",
                &mut "session-id".into(),
            )
            .run(protocol::prompt("Start", "prompt-id"), true)
            .await
        });
        let Some(TurnOutput::PromptDispatched(saved)) =
            tokio::time::timeout(TEST_TIMEOUT, events.recv())
                .await
                .unwrap()
        else {
            panic!("expected the durable wake dispatch");
        };
        saved.send(true).unwrap();
        assert!(matches!(
            tokio::time::timeout(TEST_TIMEOUT, events.recv())
                .await
                .unwrap(),
            Some(TurnOutput::PromptAccepted)
        ));
        assert!(matches!(
            tokio::time::timeout(TEST_TIMEOUT, events.recv())
                .await
                .unwrap(),
            Some(TurnOutput::Event(
                avcode_events::ThreadEvent::MessageItem { .. }
            ))
        ));
        assert!(matches!(
            tokio::time::timeout(TEST_TIMEOUT, events.recv())
                .await
                .unwrap(),
            Some(TurnOutput::Event(
                avcode_events::ThreadEvent::MessageChunk { .. }
            ))
        ));

        tokio::time::pause();
        tokio::task::yield_now().await;
        tokio::time::advance(Duration::from_secs(240)).await;
        assert!(!running.is_finished());
        tokio::time::resume();
        release.send_line(b"release".to_vec()).await.unwrap();
        assert_eq!(
            tokio::time::timeout(TEST_TIMEOUT, running)
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
            avcode_events::StopReason::Completed
        );
    }
}
