//! Sends one turn and handles its frames, cancellation and permission replies.

use std::time::Duration;

use avcode_events::{PermissionMode, PermissionOutcome, StopReason};
use serde_json::Value;
use tokio::sync::watch;
use tokio::time::{Instant, timeout_at};

use crate::driver::{Turn, progress::Progress};
use crate::harness_process::Writes;
use crate::question_replies::QuestionReplies;

use super::approval::{self, Approval};
use super::connection::{Connection, Frames, Notices, RPC_WAIT, detach};
use super::error::Error;
use super::protocol::{self, Message, RequestId, identity};
use super::question;
use super::settings::Settings;
use super::startup;
use super::translate::{self, Action, Translation, Translator};

mod answers;
mod async_answers;
mod permissions;
mod questions;
mod receipt;
mod start;
use self::permissions::Permissions;
use self::start::{Early, before_timeout, start};
pub(super) use start::request;

const INTERRUPT_RETRY_DELAY: Duration = Duration::from_millis(25);
const MAX_INTERRUPT_ATTEMPTS: u8 = 4;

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
        turn.prompt_not_written();
        return Outcome {
            result: Ok(StopReason::Cancelled),
            keep_connection: false,
        };
    }
    let client_input = identity(&params, "clientUserMessageId").map(str::to_owned);
    let mut early: Vec<_> = connection.startup.pending.drain().collect();
    let result = start(
        connection,
        turn,
        &mut frames,
        params,
        Early::new(thread, &mut early),
        limits,
    )
    .await;
    let (turn_id, cancel_deadline, acknowledged) = match result {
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
    let async_questions = std::mem::take(&mut connection.async_questions);
    let writes = Writes::new(
        connection.process.input.clone(),
        RPC_WAIT,
        turn.output_budget(),
    );
    let exchange = Exchange {
        writes,
        connection,
        turn,
        frames,
        thread,
        client_input: client_input.filter(|_| !acknowledged),
        translator: Translator::new(thread.to_owned(), turn_id).with_working_folder(limits.cwd),
        permissions: Permissions::default(),
        questions: QuestionReplies::default(),
        notices: Notices::default(),
        interrupt: None,
        interrupt_attempts: 0,
        retry_interrupt: None,
        limits,
        cancel_deadline,
        progress: Progress::new(),
        steering: None,
        async_questions,
    };
    exchange.run(early).await
}

struct Exchange<'a> {
    writes: Writes,
    connection: &'a mut Connection,
    turn: &'a Turn,
    frames: Frames,
    thread: &'a str,
    client_input: Option<String>,
    translator: Translator,
    permissions: Permissions,
    questions: QuestionReplies<RequestId, question::Reply>,
    notices: Notices,
    interrupt: Option<u64>,
    interrupt_attempts: u8,
    retry_interrupt: Option<Instant>,
    cancel_deadline: Option<Instant>,
    limits: TurnLimits<'a>,
    progress: Progress,
    steering: Option<async_answers::Steering>,
    async_questions: super::async_questions::Pending,
}

impl Exchange<'_> {
    async fn run(mut self, early: Vec<Message>) -> Outcome {
        let mut early = early.into_iter();
        let result = self.read_turn(&mut early).await;
        let confirmed = matches!(result, Ok(_) | Err(Error::TurnFailed(_)));
        let turn = self.turn;
        let questions_settled = before_timeout(turn, "question settlement", self.close_questions())
            .await
            .is_ok();
        // Root completion cannot confirm that descendants or queued work stopped.
        let keep_connection = confirmed
            && questions_settled
            && !matches!(result, Ok(StopReason::Cancelled))
            && !should_interrupt(self.turn, self.limits.mode);
        let mut declined = self.permissions.clear(self.turn, self.thread, false);
        let keep_connection = keep_connection
            && before_timeout(turn, "turn settlement", async {
                for message in early.chain(detach(&mut self.frames).await) {
                    turn.output_ready().await;
                    self.observe_input(&message);
                    self.observe_steering(&message);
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
                            self.turn.emit_frame(late.into_iter().flatten());
                        }
                        message => declined.extend(self.late_request(message)),
                    }
                }
                self.send_declines(declined)
            })
            .await
            .is_ok();
        let writes_finished = before_timeout(turn, "stdin settlement", async {
            self.writes.finish().await.map_err(Error::from)
        })
        .await
        .is_ok();
        let keep_connection = keep_connection && writes_finished;
        self.end_steering();
        if keep_connection {
            let background = self.translator.background_commands();
            for id in &background {
                self.turn.emit(avcode_events::ThreadEvent::ToolCallUpdate(
                    avcode_events::ToolCallUpdate::new(id.clone())
                        .status(avcode_events::ToolStatus::Background),
                ));
            }
            self.turn.keep_root_tools_open(background);
            self.connection.retired.remember(self.translator, self.turn);
        } else {
            use avcode_events::NativeTimelineGapReason::DriverDisconnected;
            let reason = if matches!(result, Ok(StopReason::Cancelled))
                || should_interrupt(turn, self.limits.mode)
            {
                StopReason::Cancelled
            } else {
                StopReason::Failed
            };
            self.turn
                .emit_frame(self.translator.finish_disconnected(reason));
            self.connection.drain_late(self.turn);
            for event in self.connection.retired.settle_background() {
                self.turn.emit(event);
            }
            for event in self
                .translator
                .native_gaps(DriverDisconnected)
                .into_iter()
                .chain(self.connection.retired.gaps(DriverDisconnected))
            {
                self.turn.emit(event);
            }
        }
        self.connection.async_questions = self.async_questions;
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
            self.turn.output_ready().await;
            if let Some(reason) = self.message(message).await? {
                return Ok(reason);
            }
        }
        self.read_live().await
    }

    async fn read_live(&mut self) -> Result<StopReason, Error> {
        let mut modes = self.turn.permission_mode_updates();
        loop {
            if let Some(reason) = self.read_live_frame(&mut modes).await? {
                return Ok(reason);
            }
        }
    }

    async fn read_live_frame(
        &mut self,
        modes: &mut watch::Receiver<PermissionMode>,
    ) -> Result<Option<StopReason>, Error> {
        let limits = self.limits;
        let quiet_at = self.progress.deadline(
            self.turn,
            !self.permissions.is_empty() || !self.questions.is_empty(),
        );
        let can_steer = self.can_steer();
        tokio::select! {
            biased;
            () = stop_requested(self.turn, modes, limits.mode), if self.interrupt.is_none() => {
                self.interrupt(limits.interrupt_grace).await.map(|()| None)
            }
            () = until(self.cancel_deadline), if self.cancel_deadline.is_some() => Err(Error::Timeout("turn/interrupt")),
            () = self.turn.silence_until(self.retry_interrupt), if self.retry_interrupt.is_some() => {
                self.retry_interrupt = None;
                self.send_interrupt().map(|()| None)
            }
            result = self.writes.ended() => {
                result.map_err(Error::from)?;
                Err(Error::ReaderStopped)
            }
            answer = answers::next(&mut self.permissions, &mut self.questions, &mut self.async_questions, can_steer) => {
                self.send_answer(answer).map(|()| None)
            }
            message = next_output(self.connection, &mut self.frames, self.turn) => self.message(message?).await,
            () = self.turn.silence_until(quiet_at), if self.cancel_deadline.is_none() => {
                self.progress.stalled(self.turn);
                Ok(None)
            }
        }
    }

    async fn interrupt(&mut self, grace: Duration) -> Result<(), Error> {
        self.turn.allow_stop_output();
        let deadline = *self
            .cancel_deadline
            .get_or_insert_with(|| Instant::now() + grace);
        self.send_interrupt()?;
        let declined = self.permissions.clear(self.turn, self.thread, true);
        timeout_at(deadline, async {
            self.close_questions().await?;
            self.send_declines(declined)
        })
        .await
        .map_err(|_| Error::Timeout("turn/interrupt"))?
    }

    fn send_interrupt(&mut self) -> Result<(), Error> {
        let (id, interrupt) = self.connection.request(
            "turn/interrupt",
            protocol::interrupt(self.thread, self.translator.turn_id()),
        );
        self.writes.send(interrupt)?;
        self.interrupt = Some(id);
        self.interrupt_attempts += 1;
        Ok(())
    }

    fn observe_input(&mut self, message: &Message) {
        if self.client_input.as_deref().is_some_and(|client| {
            receipt::recorded(message, self.thread, self.translator.turn_id(), client)
        }) {
            self.client_input = None;
            self.turn.acknowledge_prompt();
        }
    }

    async fn message(&mut self, message: Message) -> Result<Option<StopReason>, Error> {
        self.observe_input(&message);
        self.observe_steering(&message);
        if let Message::Response { id, result } = message {
            if self.interrupt == Some(id)
                && let Err(error) = result
            {
                // The turn can complete just before the interrupt is handled.
                // Wait for its terminal notification within the same deadline.
                self.notices.log("the harness rejected turn/interrupt");
                if retry_registration(&error, self.interrupt_attempts) {
                    self.retry_interrupt = Some(self.turn.silence_now() + INTERRUPT_RETRY_DELAY);
                }
            }
            return Ok(None);
        }
        if let Message::Notification { method, params } = &message
            && method == "thread/settings/updated"
            && identity(params, "threadId") == Some(self.thread)
        {
            let settings = &params["threadSettings"];
            for event in self
                .connection
                .reported
                .observe(&settings["model"], &settings["effort"])
            {
                self.turn.emit(event);
            }
            self.check_settings(settings).await?;
            return Ok(None);
        }
        if let Message::Notification { method, params } = &message
            && method == startup::METHOD
            && !self.connection.startup.should_show(self.thread, params)
        {
            return Ok(None);
        }
        if matches!(&message, Message::Notification { method, params }
            if method == "thread/closed" && identity(params, "threadId") == Some(self.thread))
        {
            return Err(Error::ReaderStopped);
        }
        if self.retired_activity(&message) {
            return Ok(None);
        }
        if let Message::Request { id, .. } = &message
            && (self.permissions.contains(id) || self.questions.context(id).is_some())
        {
            self.notices.log("ignored a duplicate pending callback id");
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
            self.writes.send(allow)?;
            self.turn
                .emit(avcode_events::ThreadEvent::ToolServerPermissionAllowed {
                    tool: tool.into(),
                });
            return Ok(None);
        }
        let mut update = self.translate_message(message);
        let interrupted = std::mem::take(&mut update.interrupted_children);
        let mcp_starts = std::mem::take(&mut update.mcp_starts);
        let action = self.publish(update);
        for child in interrupted {
            self.close_child_requests(&child)?;
        }
        self.describe_waiting_mcp(mcp_starts);
        match action {
            Some(Action::Approve(approval)) => self.approve(approval)?,
            Some(Action::Question(ask)) => self.ask_question(ask)?,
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
            Some(Action::Discard(response)) => self.writes.send(response)?,
            Some(Action::End {
                reason: StopReason::Failed,
                failure,
            }) => return Err(Error::TurnFailed(failure)),
            Some(Action::End { reason, .. }) => return Ok(Some(reason)),
            None => {}
        }
        Ok(None)
    }

    fn retired_activity(&mut self, message: &Message) -> bool {
        if let Some(offer) = self
            .async_questions
            .changed_late(message, Some(self.translator.turn_id()))
        {
            offer.publish(self.turn);
        }
        if let Some(events) = self.connection.retired.route(message) {
            self.turn.emit_frame(events);
            return true;
        }
        false
    }

    fn translate_message(&mut self, message: Message) -> Translation {
        let request_shape = match &message {
            Message::Request { params, .. } if log::log_enabled!(log::Level::Debug) => {
                Some(crate::permission_contract::shape(params))
            }
            _ => None,
        };
        let mut update = self.translator.translate(message);
        if let Some(
            notice @ ("undescribed app-server permission request"
            | "extra app-server permission fields"),
        ) = update.notice
        {
            if let Some(shape) = request_shape {
                self.notices.log(&format!("{notice}, shape: {shape}"));
            }
            update.notice = None;
        }
        update
    }

    fn publish(&mut self, update: Translation) -> Option<Action> {
        if update.tool_progress
            || !update.async_questions.is_empty()
            || update
                .events
                .iter()
                .any(|event| !matches!(event, avcode_events::ThreadEvent::UsageLimits(_)))
            || matches!(
                update.action,
                Some(Action::Approve(_) | Action::Question(_))
            )
        {
            self.progress.received(self.turn);
        }
        if let Some(notice) = update.notice {
            self.notices.log(notice);
        }
        self.turn.emit_frame(update.events);
        if self.cancel_deadline.is_none() {
            for offer in update.async_questions {
                self.async_questions.update(self.turn, offer);
            }
        }
        update.action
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

    fn approve(&mut self, approval: Approval) -> Result<(), Error> {
        if self.interrupt.is_some() || self.permissions.is_full() {
            self.notices
                .log("declined a permission request with no room to wait for an answer");
            return self
                .writes
                .send(approval.kind.decline(&approval.id))
                .map_err(Error::from);
        }
        self.permissions.ask(self.turn, approval);
        Ok(())
    }

    fn answer(&mut self, id: &RequestId, outcome: &PermissionOutcome) -> Result<(), Error> {
        if let Some(response) = self.permissions.answer(id, outcome, self.thread) {
            self.writes.send(response)?;
        }
        Ok(())
    }

    fn send_declines(&self, declined: Vec<Value>) -> Result<(), Error> {
        for response in declined {
            self.writes.send(response)?;
        }
        Ok(())
    }
}

async fn next_output(
    connection: &Connection,
    frames: &mut Frames,
    turn: &Turn,
) -> Result<Message, Error> {
    turn.output_ready().await;
    connection.next(frames).await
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
