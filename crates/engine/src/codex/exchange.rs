//! Sends one turn and handles its frames, cancellation and permission replies.

use std::time::Duration;

use avcode_events::{PermissionMode, PermissionOutcome, StopReason};
use serde_json::Value;
use tokio::sync::watch;
use tokio::time::{Instant, timeout_at};

use crate::driver::Turn;
use crate::question_replies::QuestionReplies;

use super::approval::{self, Approval};
use super::connection::{Connection, Frames, Notices, RPC_WAIT, detach};
use super::error::Error;
use super::protocol::{self, Message, RequestId, identity};
use super::question;
use super::settings::Settings;
use super::startup;
use super::translate::{self, Action, Translator};

mod permissions;
mod questions;
use self::permissions::Permissions;

const INTERRUPT_RETRY_DELAY: Duration = Duration::from_millis(25);
const MAX_INTERRUPT_ATTEMPTS: u8 = 4;

pub(super) async fn request(
    connection: &mut Connection,
    frames: &mut Frames,
    turn: &Turn,
    method: &'static str,
    params: Value,
) -> Result<Value, Error> {
    let (id, message) = connection.request(method, params);
    connection.send(message).await?;
    tokio::time::timeout(
        RPC_WAIT,
        wait_response(connection, frames, id, method, None, turn),
    )
    .await
    .map_err(|_| Error::Timeout(method))?
}

async fn wait_response(
    connection: &mut Connection,
    frames: &mut Frames,
    id: u64,
    method: &'static str,
    mut early: Option<Early<'_>>,
    turn: &Turn,
) -> Result<Value, Error> {
    let mut notices = Notices::default();
    loop {
        let message = connection.next(frames).await?;
        match message {
            Message::Response { id: reply, result } if reply == id => {
                return result.map_err(|error| Error::rpc(method, &error));
            }
            message => {
                if let Some(early) = &mut early
                    && translate::can_arrive_before_reply(&message, early.thread)
                {
                    early.messages.push(message);
                } else {
                    match message {
                        Message::Request { id, method, params } => {
                            notices.log("declined a server request before a turn was confirmed");
                            if let Some(event) = super::late::outside_notice(&method) {
                                turn.emit(event);
                            }
                            connection
                                .send(approval::outside_reply(&id, &method, &params))
                                .await?;
                        }
                        Message::Notification { method, params } if method == startup::METHOD => {
                            connection.startup.pending.push(&params);
                        }
                        Message::Notification { .. } => {
                            notices.log("ignored a notification during setup");
                        }
                        Message::Response { .. } => {}
                    }
                }
            }
        }
    }
}

struct Early<'a> {
    thread: &'a str,
    messages: &'a mut Vec<Message>,
}

pub(super) struct Outcome {
    pub(super) result: Result<StopReason, Error>,
    pub(super) keep_connection: bool,
}

#[derive(Clone, Copy)]
pub(super) struct TurnLimits<'a> {
    pub(super) mode: PermissionMode,
    pub(super) interrupt_grace: Duration,
    pub(super) cwd: &'a str,
    pub(super) tool_server: Option<&'a str>,
}

pub(super) async fn run(
    connection: &mut Connection,
    turn: &Turn,
    mut frames: Frames,
    thread: &str,
    params: Value,
    limits: TurnLimits<'_>,
) -> Outcome {
    if should_interrupt(turn, limits.mode) {
        return Outcome {
            result: Ok(StopReason::Cancelled),
            keep_connection: false,
        };
    }
    let mut early: Vec<_> = connection.startup.pending.drain().collect();
    let result = start(
        connection,
        turn,
        &mut frames,
        params,
        Early {
            thread,
            messages: &mut early,
        },
        limits,
    )
    .await;
    let (turn_id, cancel_deadline) = match result {
        Ok(started) => started,
        Err(error) => {
            return Outcome {
                result: if should_interrupt(turn, limits.mode) {
                    Ok(StopReason::Cancelled)
                } else {
                    Err(error)
                },
                keep_connection: false,
            };
        }
    };
    let exchange = Exchange {
        connection,
        turn,
        frames,
        thread,
        translator: Translator::new(thread.to_owned(), turn_id),
        permissions: Permissions::default(),
        questions: QuestionReplies::default(),
        notices: Notices::default(),
        interrupt: None,
        interrupt_attempts: 0,
        retry_interrupt: None,
        limits,
        cancel_deadline,
    };
    exchange.run(early).await
}

async fn start(
    connection: &mut Connection,
    turn: &Turn,
    frames: &mut Frames,
    params: Value,
    early: Early<'_>,
    limits: TurnLimits<'_>,
) -> Result<(String, Option<Instant>), Error> {
    let mut cancel_deadline = None;
    let root = identity(&params, "rootTurnId")
        .ok_or(Error::Protocol("turn/start"))?
        .to_owned();
    let (id, message) = connection.request("turn/start", params);
    let reply = async {
        connection.send_turn(message).await?;
        wait_response(connection, frames, id, "turn/start", Some(early), turn).await
    };
    let reply = tokio::time::timeout(RPC_WAIT, reply);
    tokio::pin!(reply);
    let mut modes = turn.permission_mode_updates();
    let result = tokio::select! {
        biased;
        result = &mut reply => result,
        () = stop_requested(turn, &mut modes, limits.mode) => {
            let deadline = Instant::now() + limits.interrupt_grace;
            cancel_deadline = Some(deadline);
            timeout_at(deadline, reply).await.map_err(|_| Error::Timeout("turn/start"))?
        }
    }
    .map_err(|_| Error::Timeout("turn/start"))??;
    let id = identity(&result["turn"], "id").ok_or(Error::Protocol("turn/start"))?;
    // A steer ignores our root id and returns the active turn's root id.
    match identity(&result["turn"], "rootTurnId") {
        Some(returned) if returned == root => {}
        Some(_) => return Err(Error::AlreadyRunning),
        None => return Err(Error::Protocol("turn/start")),
    }
    turn.acknowledge_prompt();
    Ok((id.to_owned(), cancel_deadline))
}

struct Exchange<'a> {
    connection: &'a mut Connection,
    turn: &'a Turn,
    frames: Frames,
    thread: &'a str,
    translator: Translator,
    permissions: Permissions,
    questions: QuestionReplies<RequestId, question::Reply>,
    notices: Notices,
    interrupt: Option<u64>,
    interrupt_attempts: u8,
    retry_interrupt: Option<Instant>,
    cancel_deadline: Option<Instant>,
    limits: TurnLimits<'a>,
}

impl Exchange<'_> {
    async fn run(mut self, early: Vec<Message>) -> Outcome {
        let mut early = early.into_iter();
        let result = self.read_turn(&mut early).await;
        let confirmed = matches!(result, Ok(_) | Err(Error::TurnFailed(_)));
        let questions_settled = tokio::time::timeout(RPC_WAIT, self.close_questions())
            .await
            .is_ok_and(|result| result.is_ok());
        if !confirmed {
            for event in self.translator.closed().events {
                self.turn.emit(event);
            }
        }
        // Root completion cannot confirm that descendants or queued work stopped.
        let keep_connection = confirmed
            && questions_settled
            && !matches!(result, Ok(StopReason::Cancelled))
            && !should_interrupt(self.turn, self.limits.mode);
        let mut declined = self.permissions.clear(self.turn, self.thread, false);
        let keep_connection = keep_connection
            && tokio::time::timeout(RPC_WAIT, async {
                for message in early.chain(detach(&mut self.frames).await) {
                    match message {
                        Message::Notification { method, params } if method == startup::METHOD => {
                            self.connection.startup.pending.push(&params);
                        }
                        Message::Notification { method, params } => {
                            let late =
                                self.translator
                                    .late_notification(&method, &params)
                                    .or_else(|| {
                                        self.connection
                                            .retired
                                            .route(&Message::Notification { method, params })
                                    });
                            for event in late.into_iter().flatten() {
                                self.turn.emit(event);
                            }
                        }
                        message => declined.extend(self.late_request(message)),
                    }
                }
                self.send_declines(declined).await
            })
            .await
            .is_ok_and(|result| result.is_ok());
        if keep_connection {
            self.connection.retired.remember(self.translator, self.turn);
        } else {
            use avcode_events::NativeTimelineGapReason::DriverDisconnected;
            self.connection.drain_late(self.turn);
            for event in self
                .translator
                .native_gaps(DriverDisconnected)
                .into_iter()
                .chain(self.connection.retired.gaps(DriverDisconnected))
            {
                self.turn.emit(event);
            }
        }
        Outcome {
            result: if !confirmed && should_interrupt(self.turn, self.limits.mode) {
                Ok(StopReason::Cancelled)
            } else {
                result
            },
            keep_connection,
        }
    }

    async fn read_turn(
        &mut self,
        early: &mut impl Iterator<Item = Message>,
    ) -> Result<StopReason, Error> {
        let limits = self.limits;
        if should_interrupt(self.turn, limits.mode) {
            self.interrupt(limits.interrupt_grace).await?;
        }
        for message in early {
            if let Some(reason) = self.message(message).await? {
                return Ok(reason);
            }
        }
        self.read_live().await
    }

    async fn read_live(&mut self) -> Result<StopReason, Error> {
        let limits = self.limits;
        let mut modes = self.turn.permission_mode_updates();
        loop {
            tokio::select! {
                biased;
                () = stop_requested(self.turn, &mut modes, limits.mode), if self.interrupt.is_none() => {
                    self.interrupt(limits.interrupt_grace).await?;
                }
                () = until(self.cancel_deadline), if self.cancel_deadline.is_some() => return Err(Error::Timeout("turn/interrupt")),
                () = until(self.retry_interrupt), if self.retry_interrupt.is_some() => {
                    self.retry_interrupt = None;
                    self.send_interrupt().await?;
                }
                message = self.connection.next(&mut self.frames) => {
                    if let Some(reason) = self.message(message?).await? {
                        return Ok(reason);
                    }
                }
                Some((id, answer)) = self.permissions.next_answer() => self.answer(&id, &answer).await?,
                (id, reply, outcome) = self.questions.next() => self.send_question(&id, reply, outcome).await?,
            }
        }
    }

    async fn interrupt(&mut self, grace: Duration) -> Result<(), Error> {
        let deadline = *self
            .cancel_deadline
            .get_or_insert_with(|| Instant::now() + grace);
        self.send_interrupt().await?;
        let declined = self.permissions.clear(self.turn, self.thread, true);
        timeout_at(deadline, async {
            self.close_questions().await?;
            self.send_declines(declined).await
        })
        .await
        .map_err(|_| Error::Timeout("turn/interrupt"))?
    }

    async fn send_interrupt(&mut self) -> Result<(), Error> {
        let deadline = self
            .cancel_deadline
            .ok_or(Error::Protocol("turn/interrupt"))?;
        let (id, interrupt) = self.connection.request(
            "turn/interrupt",
            protocol::interrupt(self.thread, self.translator.turn_id()),
        );
        timeout_at(deadline, self.connection.send(interrupt))
            .await
            .map_err(|_| Error::Timeout("turn/interrupt"))??;
        self.interrupt = Some(id);
        self.interrupt_attempts += 1;
        Ok(())
    }

    async fn message(&mut self, message: Message) -> Result<Option<StopReason>, Error> {
        if let Message::Response { id, result } = message {
            if self.interrupt == Some(id)
                && let Err(error) = result
            {
                // The turn can complete just before the interrupt is handled.
                // Wait for its terminal notification within the same deadline.
                self.notices.log("the harness rejected turn/interrupt");
                if retry_registration(&error, self.interrupt_attempts) {
                    self.retry_interrupt = Some(Instant::now() + INTERRUPT_RETRY_DELAY);
                }
            }
            return Ok(None);
        }
        if let Message::Notification { method, params } = &message
            && method == "thread/settings/updated"
            && identity(params, "threadId") == Some(self.thread)
        {
            self.check_settings(&params["threadSettings"]).await?;
            return Ok(None);
        }
        if let Message::Notification { method, params } = &message
            && method == startup::METHOD
            && !self.connection.startup.should_show(self.thread, params)
        {
            return Ok(None);
        }
        if let Some(events) = self.connection.retired.route(&message) {
            for event in events {
                self.turn.emit(event);
            }
            return Ok(None);
        }
        if self.cancel_deadline.is_none()
            && let Message::Request { id, method, params } = &message
            && self
                .translator
                .permission_turn(method, params)
                .is_some_and(|(thread, _)| thread == self.thread)
            && let Some((tool, allow)) =
                approval::avcode_tool(self.limits.tool_server, id, method, params)
        {
            self.connection.send(allow).await?;
            self.turn
                .emit(avcode_events::ThreadEvent::ToolServerPermissionAllowed {
                    tool: tool.into(),
                });
            return Ok(None);
        }
        let update = self.translator.translate(message);
        if let Some(notice) = update.notice {
            self.notices.log(notice);
        }
        for event in update.events {
            self.turn.emit(event);
        }
        match update.action {
            Some(Action::Approve(approval)) => self.approve(approval).await?,
            Some(Action::Question(ask)) => self.ask_question(ask).await?,
            Some(Action::Withdraw { id, thread }) => {
                self.permissions.withdraw(self.turn, &id, &thread);
                if self
                    .questions
                    .context(&id)
                    .is_some_and(|reply| reply.thread == thread)
                {
                    self.questions.withdraw(self.turn, &id);
                }
            }
            Some(Action::Discard(response)) => self.connection.send(response).await?,
            Some(Action::End {
                reason: StopReason::Failed,
                failure,
            }) => return Err(Error::TurnFailed(failure)),
            Some(Action::End { reason, .. }) => return Ok(Some(reason)),
            None => {}
        }
        Ok(None)
    }

    async fn check_settings(&self, reported: &Value) -> Result<(), Error> {
        let method = "thread/settings/updated";
        let expected = Settings::for_mode(self.limits.mode);
        match expected.validate_report(reported, "sandboxPolicy", method, self.limits.cwd) {
            Ok(()) => Ok(()),
            Err(Error::RecoverMode(effective)) => {
                self.turn
                    .report_permission_fallback(self.limits.mode, effective)
                    .await
                    .map_err(Error::Saving)?;
                Err(Error::ModeMismatch(method))
            }
            // This report can arrive after the prompt was accepted. Never replay it.
            Err(_) => Err(Error::ModeMismatch(method)),
        }
    }

    async fn approve(&mut self, approval: Approval) -> Result<(), Error> {
        if self.interrupt.is_some() || self.permissions.is_full() {
            self.notices
                .log("declined a permission request with no room to wait for an answer");
            return self
                .connection
                .send(approval.kind.decline(&approval.id))
                .await;
        }
        self.permissions.ask(self.turn, approval);
        Ok(())
    }

    async fn answer(&mut self, id: &RequestId, outcome: &PermissionOutcome) -> Result<(), Error> {
        if let Some(response) = self.permissions.answer(id, outcome, self.thread) {
            self.connection.send(response).await?;
        }
        Ok(())
    }

    async fn send_declines(&self, declined: Vec<Value>) -> Result<(), Error> {
        for response in declined {
            self.connection.send(response).await?;
        }
        Ok(())
    }
}

fn retry_registration(error: &Value, attempts: u8) -> bool {
    attempts < MAX_INTERRUPT_ATTEMPTS
        && error["code"] == -32600
        && error["message"] == "no active turn to interrupt"
}

async fn until(deadline: Option<Instant>) {
    if let Some(deadline) = deadline {
        tokio::time::sleep_until(deadline).await;
    } else {
        std::future::pending::<()>().await;
    }
}

fn should_interrupt(turn: &Turn, mode: PermissionMode) -> bool {
    turn.is_cancelled() || turn.permission_mode() < mode
}

async fn stop_requested(
    turn: &Turn,
    modes: &mut watch::Receiver<PermissionMode>,
    mode: PermissionMode,
) {
    tokio::select! {
        () = turn.cancelled() => {}
        _ = modes.wait_for(|current| *current < mode) => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn retries_only_the_registration_error_and_stays_within_its_attempt_budget() {
        let registration = json!({"code":-32600,"message":"no active turn to interrupt"});
        assert!(retry_registration(&registration, 1));
        assert!(!retry_registration(&registration, MAX_INTERRUPT_ATTEMPTS));
        for error in [
            json!({"code":-32600,"message":"thread not found"}),
            json!({"code":-32603,"message":"no active turn to interrupt"}),
        ] {
            assert!(!retry_registration(&error, 1));
        }
    }
}
