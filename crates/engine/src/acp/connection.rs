//! Moves bounded lines over a harness process and services requests when idle.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout, timeout_at};

use crate::harness_process::{Input, MAX_TURN_BYTES, Process, ProcessError, Reader};

use super::error::Error;
use super::protocol::{self, Frame, Id};

pub(super) const CONTROL_WAIT: Duration = Duration::from_secs(15);
const MAX_REPLAY_BYTES: usize = 128 * 1024 * 1024;
const WRITE_WAIT: Duration = Duration::from_secs(5);
const QUEUE: usize = 16;
const MAX_NOTICES: usize = 10;
type Attachment = (mpsc::Sender<Vec<u8>>, oneshot::Sender<()>);

#[derive(Debug)]
pub(super) struct Connection {
    pub(super) process: Process,
    task: JoinHandle<()>,
    attach: mpsc::Sender<Attachment>,
    terminal: watch::Receiver<Option<Arc<ProcessError>>>,
    next_id: i64,
    pub(super) late: crate::late_frames::Receiver<Value>,
}

pub(super) struct Inbox {
    lines: mpsc::Receiver<Vec<u8>>,
    bytes: usize,
    notices: usize,
    mode_updates: Vec<Value>,
    mode_updates_lost: bool,
}

impl Connection {
    pub(super) fn new(process: Process, reader: Reader) -> Self {
        let (attach, attachments) = mpsc::channel(1);
        let (failed, terminal) = watch::channel(None);
        let (late_sender, late) = crate::late_frames::channel();
        let task = tokio::spawn(read(
            reader,
            process.input.clone(),
            attachments,
            failed,
            late_sender,
        ));
        Self {
            process,
            task,
            attach,
            terminal,
            next_id: 0,
            late,
        }
    }

    pub(super) fn is_closed(&self) -> bool {
        self.attach.is_closed() || self.terminal.borrow().is_some()
    }

    pub(super) async fn attach(&self) -> Result<Inbox, Error> {
        let (sender, lines) = mpsc::channel(QUEUE);
        let (ready, attached) = oneshot::channel();
        self.attach
            .send((sender, ready))
            .await
            .map_err(|_| self.reader_error())?;
        attached.await.map_err(|_| self.reader_error())?;
        Ok(Inbox::new(lines))
    }

    pub(super) async fn send(&self, message: Value) -> Result<(), Error> {
        send(&self.process.input, &message)
            .await
            .map_err(Error::from)
    }

    pub(super) async fn request(&mut self, method: &str, params: Value) -> Result<i64, Error> {
        self.next_id += 1;
        self.send(protocol::request(self.next_id, method, params))
            .await?;
        Ok(self.next_id)
    }

    pub(super) fn reader_error(&self) -> Error {
        self.terminal
            .borrow()
            .clone()
            .map_or(Error::ReaderStopped, Error::Process)
    }

    pub(super) async fn stop(&self) {
        self.process.stop().await;
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.process.stop_blocking();
        self.task.abort();
    }
}

impl Inbox {
    fn new(lines: mpsc::Receiver<Vec<u8>>) -> Self {
        Self {
            lines,
            bytes: 0,
            notices: 0,
            mode_updates: Vec::new(),
            mode_updates_lost: false,
        }
    }

    pub(super) async fn receive(&mut self, connection: &Connection) -> Result<Value, Error> {
        self.receive_message(connection, None).await
    }

    async fn receive_message(
        &mut self,
        connection: &Connection,
        replay_at: Option<Instant>,
    ) -> Result<Value, Error> {
        loop {
            let line = if let Some(at) = replay_at {
                if Instant::now() >= at {
                    return Err(Error::TimedOut(protocol::LOAD));
                }
                timeout_at(at, self.lines.recv())
                    .await
                    .map_err(|_| Error::TimedOut(protocol::LOAD))?
            } else {
                self.lines.recv().await
            }
            .ok_or_else(|| connection.reader_error())?;
            self.bytes += line.len() + 1;
            if replay_at.is_some() && self.bytes > MAX_REPLAY_BYTES {
                return Err(Error::ReplayBudget);
            }
            if replay_at.is_none() && self.bytes > MAX_TURN_BYTES {
                return Err(Error::OutputBudget);
            }
            if let Ok(message) = serde_json::from_slice(&line) {
                return Ok(message);
            }
            self.notice("discarded malformed JSON");
        }
    }

    /// Control replies are correlated by id. Any other request still gets a reply.
    pub(super) async fn control(
        &mut self,
        connection: &mut Connection,
        method: &'static str,
        params: Value,
    ) -> Result<Value, Error> {
        self.control_observing(connection, method, params, |_| {})
            .await
    }

    pub(super) async fn control_observing(
        &mut self,
        connection: &mut Connection,
        method: &'static str,
        params: Value,
        mut observe: impl FnMut(&Value) + Send,
    ) -> Result<Value, Error> {
        let root = (method == protocol::LOAD)
            .then(|| params["sessionId"].as_str().map(str::to_owned))
            .flatten();
        let id = Id::Number(connection.request(method, params).await?);
        self.bytes = 0;
        let reply = self.control_reply(connection, &id, (method, root.as_deref()), &mut observe);
        let result = if method == protocol::LOAD {
            // Replay may take a long time, but there must be progress.
            reply.await
        } else {
            timeout(CONTROL_WAIT, reply)
                .await
                .unwrap_or(Err(Error::TimedOut(method)))
        };
        self.bytes = 0;
        result
    }

    async fn control_reply(
        &mut self,
        connection: &Connection,
        expected: &Id,
        (method, root): (&'static str, Option<&str>),
        observe: &mut impl FnMut(&Value),
    ) -> Result<Value, Error> {
        let mut replay_at = (method == protocol::LOAD).then(|| Instant::now() + CONTROL_WAIT);
        loop {
            let message = self.receive_message(connection, replay_at).await?;
            match self.frame(&message) {
                Some(Frame::Response { id, result }) if id == *expected => {
                    return result
                        .cloned()
                        .map_err(|code| Error::rpc(method, code, &message));
                }
                Some(Frame::Notification {
                    method: protocol::UPDATE,
                    params,
                }) => {
                    observe(params);
                    if let Some(at) = &mut replay_at
                        && root.is_some_and(|root| replay_progress(root, params))
                    {
                        *at = Instant::now() + CONTROL_WAIT;
                    }
                    if matches!(method, "session/set_mode" | "session/set_config_option") {
                        self.remember_mode_update(params);
                    }
                }
                Some(frame) => {
                    if let Some(reply) = inactive(frame, self) {
                        connection.send(reply).await?;
                    }
                }
                None if protocol::addresses_response(&message, expected) => {
                    return Err(Error::InvalidReply(method));
                }
                None => {
                    if let Some(reply) = protocol::invalid_callback(&message) {
                        connection.send(reply).await?;
                    }
                }
            }
        }
    }

    /// Processes frames already queued at the final pre-prompt boundary.
    pub(super) async fn ready_updates(&mut self, connection: &Connection) -> Result<(), Error> {
        for _ in 0..QUEUE {
            let line = match self.lines.try_recv() {
                Ok(line) => line,
                Err(mpsc::error::TryRecvError::Empty) => return Ok(()),
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    return Err(connection.reader_error());
                }
            };
            let Ok(message) = serde_json::from_slice(&line) else {
                self.notice("discarded pre-prompt stdout that was not JSON");
                continue;
            };
            match self.frame(&message) {
                Some(Frame::Notification {
                    method: protocol::UPDATE,
                    params,
                }) => {
                    self.remember_mode_update(params);
                }
                Some(frame) => {
                    if let Some(reply) = inactive(frame, self) {
                        connection.send(reply).await?;
                    }
                }
                None => {
                    if let Some(reply) = protocol::invalid_callback(&message) {
                        connection.send(reply).await?;
                    }
                }
            }
        }
        // A full inbox can have another frame waiting for room in the
        // reader task. Running out of drain slots gives no clean boundary.
        if self.lines.is_closed() {
            Err(connection.reader_error())
        } else {
            Err(Error::ModeUnverified)
        }
    }

    pub(super) fn remember_configuration_reply(&mut self, session: &str, result: &Value) {
        if result["configOptions"].is_array() {
            let mut update = result.clone();
            update["sessionUpdate"] = Value::from("config_option_update");
            self.remember_mode_update(&serde_json::json!({"sessionId":session,"update":update}));
        }
    }

    fn remember_mode_update(&mut self, params: &Value) {
        if self.mode_updates.len() < crate::late_frames::CAPACITY {
            self.mode_updates.push(params.clone());
        } else {
            self.mode_updates_lost = true;
        }
    }

    pub(super) fn take_mode_updates(&mut self) -> (Vec<Value>, bool) {
        (
            std::mem::take(&mut self.mode_updates),
            std::mem::take(&mut self.mode_updates_lost),
        )
    }

    pub(super) async fn finish(&mut self, connection: &Connection) -> Result<(), Error> {
        self.finish_observing(connection, |_| {}).await
    }

    pub(super) async fn finish_observing(
        &mut self,
        connection: &Connection,
        mut observe: impl FnMut(&Value),
    ) -> Result<(), Error> {
        self.lines.close();
        while let Some(line) = self.lines.recv().await {
            if let Ok(message) = serde_json::from_slice(&line) {
                if let Some(Frame::Notification {
                    method: protocol::UPDATE,
                    params,
                }) = protocol::frame(&message)
                {
                    observe(params);
                } else if let Some(reply) = self.inactive_message(&message) {
                    connection.send(reply).await?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn inactive_message(&mut self, message: &Value) -> Option<Value> {
        match self.frame(message) {
            Some(frame) => inactive(frame, self),
            None => protocol::invalid_callback(message),
        }
    }

    pub(super) fn frame<'a>(&mut self, message: &'a Value) -> Option<Frame<'a>> {
        if protocol::has_extra(
            message,
            &["jsonrpc", "id", "method", "params", "result", "error"],
        ) {
            self.notice("ignored extra JSON-RPC envelope fields");
        }
        if protocol::malformed_error(message) {
            self.notice("received a malformed JSON-RPC error object");
        }
        let frame = protocol::frame(message);
        if frame.is_none() {
            self.notice("discarded malformed JSON-RPC envelope");
        }
        frame
    }

    pub(super) fn notice(&mut self, description: &str) {
        if self.notices < MAX_NOTICES {
            self.notices += 1;
            log::debug!("ACP: {description}");
        }
    }
}

fn replay_progress(root: &str, params: &Value) -> bool {
    params["sessionId"] == root
        && matches!(
            params["update"]["sessionUpdate"].as_str(),
            Some(
                "user_message_chunk"
                    | "agent_message_chunk"
                    | "agent_thought_chunk"
                    | "tool_call"
                    | "tool_call_update"
                    | "plan"
                    | "config_option_update"
                    | "current_mode_update"
                    | "subagent_update"
            )
        )
}

async fn read(
    mut reader: Reader,
    input: Input,
    mut attachments: mpsc::Receiver<Attachment>,
    failed: watch::Sender<Option<Arc<ProcessError>>>,
    late: crate::late_frames::Sender<Value>,
) {
    let mut active = None;
    let mut notices = 0;
    loop {
        let result = tokio::select! {
            biased;
            attachment = attachments.recv() => {
                let Some((sender, ready)) = attachment else { return };
                active = Some(sender);
                let _ = ready.send(());
                continue;
            }
            line = reader.receive() => match line {
                Ok(line) => dispatch(&input, active.as_ref(), line, &mut notices, &late).await,
                Err(error) => Err(error),
            }
        };
        if let Err(error) = result {
            if let ProcessError::Exit { stderr, .. } = &error {
                log::debug!(
                    "ACP harness exited with {} bytes of retained stderr",
                    stderr.text().len()
                );
            } else {
                reader.stop().await;
            }
            failed.send_replace(Some(Arc::new(error)));
            return;
        }
    }
}

async fn dispatch(
    input: &Input,
    active: Option<&mpsc::Sender<Vec<u8>>>,
    line: Vec<u8>,
    notices: &mut usize,
    late: &crate::late_frames::Sender<Value>,
) -> Result<(), ProcessError> {
    let line = match active {
        Some(sender) => match sender.send(line).await {
            Ok(()) => return Ok(()),
            Err(closed) => closed.0,
        },
        None => line,
    };
    let Ok(message) = serde_json::from_slice::<Value>(&line) else {
        return Ok(());
    };
    match protocol::frame(&message) {
        Some(Frame::Request { id, method, .. }) => send(input, &inactive_reply(&id, method)).await,
        Some(Frame::UnsupportedRequestId(id)) => {
            send(input, &protocol::unsupported_request_id(id)).await
        }
        Some(Frame::Notification {
            method: protocol::UPDATE,
            params,
        }) => {
            late.offer(params.clone());
            Ok(())
        }
        Some(Frame::Response { .. }) if *notices < MAX_NOTICES => {
            *notices += 1;
            log::debug!("ACP: discarded a response without a pending request");
            Ok(())
        }
        None => {
            if let Some(reply) = protocol::invalid_callback(&message) {
                send(input, &reply).await?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

pub(super) fn inactive(frame: Frame<'_>, inbox: &mut Inbox) -> Option<Value> {
    match frame {
        Frame::Request { id, method, .. } => Some(inactive_reply(&id, method)),
        Frame::UnsupportedRequestId(id) => Some(protocol::unsupported_request_id(id)),
        Frame::Response { .. } => {
            inbox.notice("discarded a response without a pending request");
            None
        }
        Frame::Notification {
            method: protocol::UPDATE | protocol::WITHDRAW,
            ..
        } => None,
        Frame::Notification { .. } => {
            inbox.notice("ignored an unknown ACP notification");
            None
        }
    }
}

fn inactive_reply(id: &Id, method: &str) -> Value {
    match method {
        protocol::PERMISSION => {
            protocol::permission_answer(id, &avcode_events::PermissionOutcome::Cancelled)
        }
        protocol::ELICITATION => super::questions::negative(id, "decline"),
        _ => protocol::method_not_found(id),
    }
}

#[cfg(all(test, unix))]
mod tests;

async fn send(input: &Input, value: &Value) -> Result<(), ProcessError> {
    let line = serde_json::to_vec(value).map_err(|error| ProcessError::Encode(error.into()))?;
    timeout(WRITE_WAIT, input.send_line(line))
        .await
        .map_err(|_| ProcessError::WriteTimeout)?
        .map_err(ProcessError::Write)
}
