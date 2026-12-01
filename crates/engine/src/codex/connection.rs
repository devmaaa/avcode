//! Owns one process and drains its stdout even between turns.

use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use crate::harness_process::{
    Input, LaunchPlan, MAX_TURN_BYTES, Process, ProcessError, ProcessGroups, Reader,
};

use super::CodexConfig;
use super::error::Error;
use super::late::Activity;
use super::protocol::{self, Message};
use super::startup::{self, Backlog, Startup};

pub(super) const RPC_WAIT: Duration = Duration::from_secs(5);
const QUEUE: usize = 16;
const MAX_NOTICES: usize = 10;
const SESSION_VARIABLES: &[&str] = &["CODEX_THREAD_ID", "CODEX_INTERNAL_ORIGINATOR_OVERRIDE"];

type Attachment = (mpsc::Sender<Frame>, oneshot::Sender<()>);

pub(super) struct Connection {
    pub(super) process: Process,
    reader: JoinHandle<()>,
    attachments: mpsc::Sender<Attachment>,
    terminal: watch::Receiver<Option<Arc<ProcessError>>>,
    next_id: u64,
    pub(super) startup: Startup,
    pub(super) late: crate::late_frames::Receiver<Activity>,
    pub(super) retired: super::late::Retired,
}

pub(super) type Frames = mpsc::Receiver<Frame>;

pub(super) enum Frame {
    Message(Message),
    BudgetExceeded,
}

pub(super) async fn detach(frames: &mut Frames) -> Vec<Message> {
    frames.close();
    let mut unread = Vec::new();
    while let Some(frame) = frames.recv().await {
        if let Frame::Message(message) = frame {
            unread.push(message);
        }
    }
    unread
}

impl Connection {
    pub(super) fn spawn(
        config: &CodexConfig,
        directory: &Path,
        groups: &ProcessGroups,
    ) -> Result<Self, Error> {
        let (process, reader) =
            Process::launch(groups, config.launch.as_ref(), &config.executable, |plan| {
                launch_command(config, directory, plan)
            })?;
        let (attachments, receive) = mpsc::channel(1);
        let (failed, terminal) = watch::channel(None);
        let (late_sender, late) = crate::late_frames::channel();
        let input = process.input.clone();
        let reader = tokio::spawn(read(reader, input, receive, failed, late_sender));
        Ok(Self {
            process,
            reader,
            attachments,
            terminal,
            next_id: 1,
            startup: Startup::default(),
            late,
            retired: super::late::Retired::default(),
        })
    }

    pub(super) fn is_closed(&self) -> bool {
        self.attachments.is_closed() || self.terminal.borrow().is_some()
    }

    pub(super) async fn attach(&self) -> Result<Frames, Error> {
        let (send, frames) = mpsc::channel(QUEUE);
        let (ready, attached) = oneshot::channel();
        tokio::time::timeout(RPC_WAIT, async {
            self.attachments
                .send((send, ready))
                .await
                .map_err(|_| self.reader_error())?;
            attached.await.map_err(|_| self.reader_error())?;
            Ok(frames)
        })
        .await
        .map_err(|_| Error::Timeout("the output reader"))?
    }

    pub(super) fn reader_error(&self) -> Error {
        self.terminal
            .borrow()
            .clone()
            .map_or(Error::ReaderStopped, Error::Process)
    }

    pub(super) fn request(&mut self, method: &str, params: Value) -> (u64, Value) {
        let id = self.next_id;
        self.next_id += 1;
        (id, protocol::request(id, method, params))
    }

    pub(super) async fn send(&self, value: Value) -> Result<(), Error> {
        self.send_turn(value).await.map_err(|error| match error {
            Error::Unsent(error) => *error,
            error => error,
        })
    }

    /// Only a failed write of the new `turn/start` itself is safe to retry.
    pub(super) async fn send_turn(&self, value: Value) -> Result<(), Error> {
        let Err(error) = write(&self.process.input, value).await else {
            return Ok(());
        };
        let ProcessError::Write(write) = &error else {
            return Err(error.into());
        };
        if write.source.kind() != ErrorKind::BrokenPipe {
            return Err(error.into());
        }
        // A startup exit can close stdin before the reader collects stderr.
        let unsent = !write.line_sent;
        let mut terminal = self.terminal.clone();
        let error = match tokio::time::timeout(RPC_WAIT, terminal.wait_for(Option::is_some)).await {
            Ok(Ok(process)) => process.clone().map_or(Error::ReaderStopped, Error::Process),
            _ => error.into(),
        };
        Err(if unsent {
            Error::Unsent(Box::new(error))
        } else {
            error
        })
    }

    pub(super) async fn stop(&self) {
        self.process.stop().await;
    }

    pub(super) async fn next(&self, frames: &mut Frames) -> Result<Message, Error> {
        match frames.recv().await {
            Some(Frame::Message(message)) => Ok(message),
            Some(Frame::BudgetExceeded) => Err(Error::TurnBudget),
            None => Err(self.reader_error()),
        }
    }
}

fn launch_command(config: &CodexConfig, directory: &Path, plan: Option<&LaunchPlan>) -> Command {
    let mut command = Command::new(plan.map_or(&config.executable, |plan| &plan.executable));
    if let Some(environment) = plan
        .map(|plan| &plan.variables)
        .or(config.environment.as_ref())
    {
        command.env_clear().envs(environment.iter().cloned());
    }
    for name in SESSION_VARIABLES {
        command.env_remove(name);
    }
    command.arg("app-server").current_dir(directory);
    command
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.process.stop_blocking();
        self.reader.abort();
    }
}

struct Route {
    frames: Option<mpsc::Sender<Frame>>,
    bytes: usize,
    startup: Backlog,
    late: crate::late_frames::Sender<Activity>,
}

impl Route {
    fn attach(&mut self, frames: mpsc::Sender<Frame>) {
        self.bytes = 0;
        for message in self.startup.drain() {
            // The backlog is smaller than a fresh attachment's capacity.
            let _ = frames.try_send(Frame::Message(message));
        }
        self.frames = Some(frames);
    }

    async fn send(
        &mut self,
        line: Vec<u8>,
        input: &Input,
        notices: &mut Notices,
    ) -> Result<(), ProcessError> {
        if let Some(frames) = self.frames.as_ref()
            && !frames.is_closed()
        {
            self.bytes += line.len() + 1;
            if self.bytes > MAX_TURN_BYTES {
                let _ = frames.send(Frame::BudgetExceeded).await;
                self.frames = None;
                return Ok(());
            }
            if let Some(message) = notices.decode(&line)
                && let Err(error) = frames.send(Frame::Message(message)).await
                && let Frame::Message(message) = error.0
            {
                self.between_turns(message, input, notices).await?;
            }
        } else if let Some(message) = notices.decode(&line) {
            self.between_turns(message, input, notices).await?;
        }
        Ok(())
    }

    async fn between_turns(
        &mut self,
        message: Message,
        input: &Input,
        notices: &mut Notices,
    ) -> Result<(), ProcessError> {
        match message {
            Message::Request { id, method, params } => {
                notices.log("declined a server request between turns");
                if let Some(event) = super::late::outside_notice(&method) {
                    self.late.offer(Activity::Notice(event));
                }
                write(input, super::approval::outside_reply(&id, &method, &params)).await?;
            }
            Message::Notification { method, params } if method == startup::METHOD => {
                self.startup.push(&params);
            }
            message @ Message::Notification { .. } if super::late::candidate(&message) => {
                self.late.offer(Activity::Protocol(message));
            }
            Message::Notification { .. } => {
                notices.log("ignored an app-server notification between turns");
            }
            Message::Response { .. } => {}
        }
        Ok(())
    }
}

async fn read(
    mut reader: Reader,
    input: Input,
    mut attachments: mpsc::Receiver<Attachment>,
    failed: watch::Sender<Option<Arc<ProcessError>>>,
    late: crate::late_frames::Sender<Activity>,
) {
    let mut route = Route {
        frames: None,
        bytes: 0,
        startup: Backlog::default(),
        late,
    };
    let mut notices = Notices::default();
    loop {
        let result = tokio::select! {
            attachment = attachments.recv() => {
                let Some((frames, ready)) = attachment else { return };
                route.attach(frames);
                let _ = ready.send(());
                Ok(())
            }
            line = reader.receive() => match line {
                Ok(line) => route.send(line, &input, &mut notices).await,
                Err(error) => Err(error),
            }
        };
        if let Err(error) = result {
            if !matches!(error, ProcessError::Exit { .. }) {
                reader.stop().await;
            }
            failed.send_replace(Some(Arc::new(error)));
            return;
        }
    }
}

#[derive(Default)]
pub(super) struct Notices {
    count: usize,
    suppressed: usize,
}

impl Notices {
    pub(super) fn log(&mut self, notice: &'static str) {
        self.count = self.count.saturating_add(1);
        if self.count <= MAX_NOTICES {
            log::debug!("Codex: {notice}");
        } else {
            self.suppressed = self.suppressed.saturating_add(1);
            if self.count.is_power_of_two() {
                self.flush();
            }
        }
    }

    fn flush(&mut self) {
        if self.suppressed != 0 {
            log::debug!("Codex: {} additional protocol notices", self.suppressed);
            self.suppressed = 0;
        }
    }

    fn decode(&mut self, line: &[u8]) -> Option<Message> {
        match Message::decode(line) {
            Some((message, extra)) => {
                if extra {
                    self.log("ignored unrecognized fields in an app-server envelope");
                }
                Some(message)
            }
            None => {
                self.log("ignored a malformed app-server message");
                None
            }
        }
    }
}

impl Drop for Notices {
    fn drop(&mut self) {
        self.flush();
    }
}

async fn write(input: &Input, value: Value) -> Result<(), ProcessError> {
    let line = serde_json::to_vec(&value).map_err(|error| ProcessError::Encode(error.into()))?;
    tokio::time::timeout(RPC_WAIT, input.send_line(line))
        .await
        .map_err(|_| ProcessError::WriteTimeout)?
        .map_err(ProcessError::Write)
}

#[cfg(test)]
mod tests {
    use std::ffi::{OsStr, OsString};
    use std::sync::Mutex;

    use super::*;

    #[tokio::test]
    async fn detaching_keeps_a_frame_for_which_the_reader_holds_a_permit() {
        let (send, mut frames) = mpsc::channel(1);
        let permit = send.reserve().await.unwrap();
        let detaching = detach(&mut frames);
        tokio::pin!(detaching);
        assert!(
            tokio::time::timeout(Duration::ZERO, &mut detaching)
                .await
                .is_err()
        );
        permit.send(Frame::Message(Message::Request {
            id: protocol::RequestId::Number(1_u64.into()),
            method: "item/commandExecution/requestApproval".into(),
            params: Value::Null,
        }));
        assert!(matches!(
            detaching.await.as_slice(),
            [Message::Request { .. }]
        ));
    }

    #[test]
    fn keeps_bounded_counts_after_individual_notices_stop() {
        static LOG: Capture = Capture(Mutex::new(Vec::new()));
        log::set_logger(&LOG).unwrap();
        log::set_max_level(log::LevelFilter::Debug);
        {
            let mut notices = Notices::default();
            for _ in 0..34 {
                notices.log("notice budget test");
            }
        }
        let entries = LOG.0.lock().unwrap();
        assert_eq!(
            entries
                .iter()
                .filter(|entry| entry.contains("notice budget test"))
                .count(),
            10
        );
        assert!(
            entries
                .iter()
                .any(|entry| entry.contains("additional protocol notices"))
        );
        assert!(entries.len() <= 14);
    }

    struct Capture(Mutex<Vec<String>>);

    impl log::Log for Capture {
        fn enabled(&self, _: &log::Metadata<'_>) -> bool {
            true
        }

        fn log(&self, record: &log::Record<'_>) {
            let text = record.args().to_string();
            if text.contains("notice budget test")
                || (text.contains("additional protocol notices")
                    && record.target().ends_with("codex::connection"))
            {
                self.0.lock().unwrap().push(text);
            }
        }

        fn flush(&self) {}
    }

    #[test]
    fn launch_preserves_the_selected_environment_and_drops_session_markers() {
        let config = CodexConfig::new("/test/replay-harness").environment(
            SESSION_VARIABLES
                .iter()
                .map(|&name| (OsString::from(name), OsString::from("enclosing")))
                .chain([(OsString::from("HTTPS_PROXY"), OsString::from("chosen"))])
                .collect(),
        );
        let command = launch_command(&config, Path::new("/project"), None);
        assert_eq!(command.as_std().get_program(), "/test/replay-harness");
        assert_eq!(
            command.as_std().get_current_dir(),
            Some(Path::new("/project"))
        );
        assert!(command.as_std().get_args().eq(["app-server"]));
        let environment: std::collections::HashMap<_, _> = command.as_std().get_envs().collect();
        assert_eq!(
            environment[OsStr::new("HTTPS_PROXY")],
            Some(OsStr::new("chosen"))
        );
        for name in SESSION_VARIABLES {
            assert_eq!(environment.get(OsStr::new(name)).copied().flatten(), None);
        }
    }
}
