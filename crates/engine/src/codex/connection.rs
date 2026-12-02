//! Owns one process and drains its stdout even between turns.

use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use avcode_discovery::launch_setting_allowed;
use avcode_events::Harness;
use serde_json::Value;
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use crate::harness_process::{Input, LaunchPlan, Process, ProcessError, ProcessGroups, Reader};

use super::CodexConfig;
use super::error::Error;
use super::late::Activity;
use super::protocol::{self, Message};
use super::startup::{self, Backlog, Startup};

pub(super) const RPC_WAIT: Duration = Duration::from_secs(5);
const QUEUE: usize = 16;
const MAX_NOTICES: usize = 10;
const SESSION_VARIABLES: &[&str] = &["CODEX_THREAD_ID", "CODEX_INTERNAL_ORIGINATOR_OVERRIDE"];

type Attachment = (mpsc::Sender<Message>, oneshot::Sender<()>);

pub(super) struct Connection {
    pub(super) process: Process,
    reader: JoinHandle<()>,
    attachments: mpsc::Sender<Attachment>,
    terminal: watch::Receiver<Option<Arc<ProcessError>>>,
    pub(super) activity: watch::Receiver<()>,
    next_id: u64,
    pub(super) startup: Startup,
    pub(super) late: crate::late_frames::Receiver<Activity>,
    pub(super) retired: super::late::Retired,
    pub(super) reported: super::choice::Reported,
    pub(super) async_questions: super::async_questions::Pending,
    pub(super) choices: super::choice::Applied,
}

pub(super) type Frames = mpsc::Receiver<Message>;

pub(super) async fn detach(frames: &mut Frames) -> Vec<Message> {
    frames.close();
    let mut unread = Vec::new();
    while let Some(frame) = frames.recv().await {
        unread.push(frame);
    }
    unread
}

impl Connection {
    pub(super) fn spawn(
        config: &CodexConfig,
        directory: &Path,
        groups: &ProcessGroups,
    ) -> Result<Self, Error> {
        let (process, reader) = Process::launch(
            groups,
            Harness::Codex,
            config.launch.as_ref(),
            &config.executable,
            |plan| launch_command(config, directory, plan),
        )?;
        let (attachments, receive) = mpsc::channel(1);
        let (failed, terminal) = watch::channel(None);
        let (read_frame, activity) = watch::channel(());
        let (late_sender, late) = crate::late_frames::channel();
        let input = process.input.clone();
        let reader = tokio::spawn(read(
            reader,
            input,
            receive,
            failed,
            late_sender,
            read_frame,
        ));
        Ok(Self {
            process,
            reader,
            attachments,
            terminal,
            activity,
            next_id: 1,
            startup: Startup::default(),
            late,
            retired: super::late::Retired::default(),
            reported: super::choice::Reported::default(),
            async_questions: super::async_questions::Pending::default(),
            choices: super::choice::Applied::default(),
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
        self.send_turn(value, None)
            .await
            .map_err(|error| match error {
                Error::Unsent(error) => *error,
                error => error,
            })
    }

    /// Only a failed write of the new `turn/start` itself is safe to retry.
    pub(super) fn send_turn(
        &self,
        value: Value,
        budget: Option<crate::driver::output_budget::OutputBudget>,
    ) -> impl Future<Output = Result<(), Error>> + use<> {
        send_turn(
            self.process.input.clone(),
            self.terminal.clone(),
            value,
            budget,
        )
    }

    pub(super) async fn stop(&self) {
        self.process.stop().await;
    }

    pub(super) async fn next(&self, frames: &mut Frames) -> Result<Message, Error> {
        frames.recv().await.ok_or_else(|| self.reader_error())
    }
}

async fn send_turn(
    input: Input,
    mut terminal: watch::Receiver<Option<Arc<ProcessError>>>,
    value: Value,
    budget: Option<crate::driver::output_budget::OutputBudget>,
) -> Result<(), Error> {
    let Err(error) = input
        .send_json_while_reading(&value, RPC_WAIT, budget.as_ref())
        .await
    else {
        return Ok(());
    };
    let ProcessError::Write(write) = &error else {
        return Err(error.into());
    };
    if write.may_have_written || write.source.kind() != ErrorKind::BrokenPipe {
        return Err(error.into());
    }
    // A startup exit can close stdin before the reader collects stderr.
    let error = match tokio::time::timeout(RPC_WAIT, terminal.wait_for(Option::is_some)).await {
        Ok(Ok(process)) => process.clone().map_or(Error::ReaderStopped, Error::Process),
        _ => error.into(),
    };
    Err(Error::Unsent(Box::new(error)))
}

fn launch_command(config: &CodexConfig, directory: &Path, plan: Option<&LaunchPlan>) -> Command {
    let mut command = Command::new(plan.map_or(&config.executable, |plan| &plan.executable));
    if let Some(environment) = plan
        .map(|plan| &plan.variables)
        .or(config.environment.as_ref())
    {
        command.env_clear().envs(
            environment
                .iter()
                .filter(|(name, value)| launch_setting_allowed(Harness::Codex, name, value))
                .cloned(),
        );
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
    frames: Option<mpsc::Sender<Message>>,
    startup: Backlog,
    late: crate::late_frames::Sender<Activity>,
}

impl Route {
    fn attach(&mut self, frames: mpsc::Sender<Message>) {
        for message in self.startup.drain() {
            // The backlog is smaller than a fresh attachment's capacity.
            let _ = frames.try_send(message);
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
            if let Some(message) = notices.decode(&line)
                && let Err(error) = frames.send(message).await
            {
                self.between_turns(error.0, input, notices).await?;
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
                    self.late.offer(Activity::Notice(Box::new(event)));
                }
                write(input, super::approval::outside_reply(&id, &method, &params)).await?;
            }
            Message::Notification { method, params } if method == startup::METHOD => {
                self.startup.push(&params);
            }
            Message::Notification { method, params }
                if method == startup::HOOK_COMPLETED && params["turnId"].is_null() =>
            {
                self.startup.push_hook(&params);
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
    read_frame: watch::Sender<()>,
) {
    let mut route = Route {
        frames: None,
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
            line = async {
                if route.frames.as_ref().is_none_or(mpsc::Sender::is_closed) {
                    reader.while_routing(route.late.ready()).await;
                }
                reader.receive().await
            } => match line {
                Ok(line) => {
                    read_frame.send_replace(());
                    reader.while_routing(route.send(line, &input, &mut notices)).await
                }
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
    input.send_json(&value, RPC_WAIT).await
}

#[cfg(test)]
mod tests {
    use std::ffi::{OsStr, OsString};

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
        permit.send(Message::Request {
            id: protocol::RequestId::Number(1_u64.into()),
            method: "item/commandExecution/requestApproval".into(),
            params: Value::Null,
        });
        assert!(matches!(
            detaching.await.as_slice(),
            [Message::Request { .. }]
        ));
    }

    #[test]
    fn keeps_bounded_counts_after_individual_notices_stop() {
        let entries = crate::test_log::capture(|| {
            let mut notices = Notices::default();
            for _ in 0..34 {
                notices.log("notice budget test");
            }
        });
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
