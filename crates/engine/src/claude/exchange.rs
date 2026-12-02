//! Moves a correlated turn's frames and permission answers.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use avcode_events::{
    PermissionMode, PermissionOutcome, StopReason, ThreadEvent, ToolCallId, ToolStatus,
};
use serde_json::Value;
use tokio::sync::{mpsc, watch};
use tokio::task::{AbortHandle, JoinSet};

use super::Mode;
use super::connection::{Connection, Frame, RoutedPrompt};
use super::error::Error;
use super::mode::StartupMode;
use super::protocol;
use super::question;
use super::translate::{Action, History, Permission, Translation, Translator};
use crate::driver::{
    Turn,
    progress::{self, Progress},
};
use crate::question_replies::QuestionReplies;

mod questions;
mod startup;

const MAX_PERMISSIONS: usize = 32;
const MAX_NOTICES: usize = 10;
pub(super) struct Exchange<'a> {
    connection: &'a Connection,
    tool_server: Option<&'a str>,
    turn: &'a Turn,
    session_id: &'a mut String,
    route: RoutedPrompt,
    queued: VecDeque<Frame>,
    updates: watch::Receiver<PermissionMode>,
    mode: Mode,
    translator: Translator,
    replies: JoinSet<(Permission, PermissionOutcome)>,
    permissions: HashMap<String, PendingPermission>,
    questions: QuestionReplies<String, question::Reply>,
    notices: usize,
    started: bool,
    acknowledged: bool,
    mode_change_pending: bool,
    progress: Progress,
}

impl<'a> Exchange<'a> {
    pub(super) fn new(
        connection: &'a Connection,
        turn: &'a Turn,
        route: RoutedPrompt,
        history: History,
        prompt_id: &str,
        session_id: &'a mut String,
    ) -> Self {
        let mut translator = Translator::with_history(history, prompt_id);
        translator.session_changed(session_id);
        Self {
            connection,
            tool_server: None,
            turn,
            session_id,
            route,
            queued: VecDeque::new(),
            updates: turn.permission_mode_updates(),
            mode: connection.mode(),
            translator,
            replies: JoinSet::new(),
            permissions: HashMap::new(),
            questions: QuestionReplies::default(),
            notices: 0,
            started: false,
            acknowledged: false,
            mode_change_pending: false,
            progress: Progress::new(),
        }
    }

    pub(super) fn with_tool_server(mut self, server: Option<&'a str>) -> Self {
        self.tool_server = server;
        self
    }

    pub(super) async fn run(&mut self, prompt: Value, startup: bool) -> Result<StopReason, Error> {
        self.before_prompt(startup).await?;
        if !self.write_prompt(prompt).await? {
            return Ok(StopReason::Cancelled);
        }
        self.progress.received(self.turn);
        let ownership_deadline = tokio::time::Instant::now() + Duration::from_secs(90);
        loop {
            let quiet_at = self.progress.deadline(
                self.turn,
                !self.permissions.is_empty() || !self.questions.is_empty(),
            );
            tokio::select! {
                biased;
                Ok(()) = self.updates.changed() => self.sync_mode(false).await?,
                frame = next_frame(&mut self.queued, &mut self.route.frames) => {
                    if let Some(reason) = self.read_frame(frame).await? {
                        return Ok(reason);
                    }
                }
                () = tokio::time::sleep_until(ownership_deadline), if !self.started => {
                    return Err(Error::PromptUncertain);
                }
                () = progress::until(quiet_at) => self.progress.stalled(self.turn),
                Some(Ok((request, outcome))) = self.replies.join_next() => {
                    self.answer_permission(&request, &outcome).await?;
                }
                (id, reply, outcome) = self.questions.next() => {
                    self.reply_to_question(&id, reply, outcome).await?;
                }
            }
            tokio::task::yield_now().await;
        }
    }

    async fn write_prompt(&self, prompt: Value) -> Result<bool, Error> {
        self.turn.may_write_prompt().await.map_err(Error::Saving)?;
        if self.turn.is_cancelled() {
            self.turn.prompt_not_written();
            return Ok(false);
        }
        self.route.may_write();
        self.connection
            .send_prompt(prompt)
            .await
            .inspect_err(|error| {
                if matches!(error, Error::PromptNotSent(_)) {
                    self.turn.prompt_not_written();
                }
            })
            .map_err(|error| match error {
                Error::PromptNotSent(_) => error,
                _ => error.after_possible_delivery(),
            })?;
        Ok(true)
    }

    async fn read_frame(&mut self, frame: Option<Frame>) -> Result<Option<StopReason>, Error> {
        match frame {
            Some(Frame::Output(line)) => {
                if let Some((reason, detail)) = self.output(&line, false).await? {
                    if reason == StopReason::Failed {
                        return Err(Error::TurnFailed(detail.unwrap_or_else(|| {
                            crate::driver::DriverError::new("Claude Code reported a turn error")
                        })));
                    }
                    return Ok(Some(reason));
                }
            }
            Some(Frame::BudgetExceeded) => return Err(Error::TurnBudget),
            Some(Frame::DidNotStart) => {
                self.acknowledge_prompt();
                return Err(Error::PromptNotStarted);
            }
            Some(Frame::Acknowledged) => self.acknowledge_prompt(),
            Some(Frame::PromptUncertain) => return Err(Error::PromptUncertain),
            Some(Frame::EarlyOutputLost) => self.turn.emit(ThreadEvent::EngineNotice {
                text: "Earlier Claude Code output exceeded the amount avcode could hold while confirming the prompt.".into(),
            }),
            Some(Frame::SettingsNotApplied(scope)) => return Err(Error::SettingsNotApplied(scope)),
            Some(Frame::SessionNotice(text)) => self.turn.emit(ThreadEvent::EngineNotice { text: text.into() }),
            Some(Frame::McpUnavailable) => self.turn.emit(ThreadEvent::ToolServerUnavailable),
            Some(Frame::Started) => self.mark_started(),
            Some(Frame::SessionChanged(id)) => self.save_session(id).await?,
            Some(Frame::InterruptAck(_)) => {}
            Some(Frame::InitialMode(reported)) => self.initial_mode(reported).await?,
            Some(Frame::ReportedMode(reported)) => self.reported_mode(reported).await?,
            None if !self.started => return Err(self.connection.reader_error().after_possible_delivery()),
            None => return Err(self.connection.reader_error()),
        }
        Ok(None)
    }

    async fn answer_permission(
        &mut self,
        request: &Permission,
        outcome: &PermissionOutcome,
    ) -> Result<(), Error> {
        if self.permissions.remove(&request.request_id).is_some() {
            self.connection
                .send(protocol::permission_answer(request, outcome))
                .await?;
            if matches!(outcome, PermissionOutcome::Selected { option } if option.0 == protocol::REJECT)
                && let Some(event) = self
                    .translator
                    .decline_tool(&request.tool_call, request.subagent.as_deref())
            {
                self.turn.emit(event);
            }
        }
        Ok(())
    }

    async fn save_session(&mut self, id: String) -> Result<(), Error> {
        self.turn
            .replace_harness_session(id.clone())
            .await
            .map_err(Error::Saving)?;
        self.translator.session_changed(&id);
        *self.session_id = id;
        Ok(())
    }

    async fn sync_mode(&mut self, verify: bool) -> Result<(), Error> {
        let desired = Mode(*self.updates.borrow_and_update());
        if self.mode == desired && !verify {
            return Ok(());
        }
        match self.hold(desired).await {
            Err(Error::ModeNarrower(reported)) => self.fall_back(desired, reported, true).await,
            Err(Error::ModeRejected) if desired.0 == PermissionMode::AutoReview => {
                self.fall_back(desired, Mode(PermissionMode::AcceptEdits), false)
                    .await
            }
            result => result,
        }
    }

    async fn initial_mode(&mut self, report: StartupMode) -> Result<(), Error> {
        match report {
            StartupMode::Reported(reported) if reported == self.mode => Ok(()),
            StartupMode::Reported(reported) if reported.0 < self.mode.0 => {
                self.fall_back(self.mode, reported, true).await
            }
            StartupMode::Missing if self.mode.0 == PermissionMode::AutoReview => {
                self.fall_back(self.mode, Mode(PermissionMode::AcceptEdits), false)
                    .await
            }
            _ => Err(Error::ModeMismatch),
        }
    }

    async fn reported_mode(&mut self, reported: Mode) -> Result<(), Error> {
        if reported == self.mode {
            return Ok(());
        }
        if reported.0 < self.mode.0 {
            return self.fall_back(self.mode, reported, true).await;
        }
        let hold = self
            .turn
            .report_permission_mode(reported.0)
            .await
            .map_err(Error::Saving)?;
        self.confirm_mode(hold, Some(reported)).await
    }

    async fn fall_back(
        &mut self,
        requested: Mode,
        fallback: Mode,
        confirmed: bool,
    ) -> Result<(), Error> {
        let hold = self
            .turn
            .report_permission_fallback(requested.0, fallback.0)
            .await
            .map_err(Error::Saving)?;
        self.confirm_mode(hold, confirmed.then_some(fallback)).await
    }

    async fn confirm_mode(
        &mut self,
        hold: PermissionMode,
        reported: Option<Mode>,
    ) -> Result<(), Error> {
        let desired = Mode(hold);
        if reported == Some(desired) {
            self.mode = desired;
            self.connection.remember_mode(desired);
            Ok(())
        } else {
            self.hold(desired).await
        }
    }

    async fn hold(&mut self, desired: Mode) -> Result<(), Error> {
        self.mode_change_pending = true;
        let result = self.wait_for_mode(desired).await;
        self.mode_change_pending = false;
        if result.is_ok() {
            self.mode = desired;
        }
        result
    }

    async fn wait_for_mode(&mut self, desired: Mode) -> Result<(), Error> {
        let reply = self.connection.set_mode(desired);
        tokio::pin!(reply);
        loop {
            tokio::select! {
                biased;
                result = &mut reply => return result,
                frame = self.route.frames.recv() => {
                    let frame = frame.ok_or_else(|| self.connection.reader_error())?;
                    if matches!(frame, Frame::BudgetExceeded) {
                        return Err(Error::TurnBudget);
                    }
                    // The acknowledgement is on this same stream. Pull frames
                    // through the bounded route until it arrives, preserving
                    // their wire order within the turn's stdout byte budget.
                    self.queued.push_back(frame);
                }
            }
        }
    }

    pub(super) async fn interrupt(&mut self, id: &str, grace: Duration) -> bool {
        self.replies.abort_all();
        self.translator.cancelling();
        tokio::time::timeout(grace, self.confirm_interrupt(id))
            .await
            .is_ok_and(|confirmed| confirmed)
    }

    async fn confirm_interrupt(&mut self, id: &str) -> bool {
        if self.mode_change_pending
            || *self.updates.borrow() != self.mode.0
            || self.connection.send(protocol::interrupt(id)).await.is_err()
        {
            return false;
        }
        if self.close_questions().await.is_err() {
            return false;
        }
        let mut acknowledged = false;
        let mut ended = false;
        loop {
            let frame = tokio::select! {
                biased;
                _ = self.updates.changed() => return false,
                frame = next_frame(&mut self.queued, &mut self.route.frames) => match frame {
                    Some(frame) => frame,
                    None => return false,
                },
            };
            match frame {
                Frame::InterruptAck(true) => acknowledged = true,
                Frame::Acknowledged => self.acknowledge_prompt(),
                Frame::Started => self.mark_started(),
                Frame::SessionChanged(id) => {
                    if self.save_session(id).await.is_err() {
                        return false;
                    }
                }
                Frame::SessionNotice(text) => self
                    .turn
                    .emit(ThreadEvent::EngineNotice { text: text.into() }),
                Frame::McpUnavailable => self.turn.emit(ThreadEvent::ToolServerUnavailable),
                Frame::InitialMode(_)
                | Frame::SettingsNotApplied(_)
                | Frame::ReportedMode(_)
                | Frame::InterruptAck(false)
                | Frame::DidNotStart
                | Frame::PromptUncertain
                | Frame::EarlyOutputLost
                | Frame::BudgetExceeded => {
                    return false;
                }
                Frame::Output(line) => match self.output(&line, true).await {
                    Ok(Some(_)) => ended = true,
                    Ok(None) => {}
                    Err(_) => return false,
                },
            }
            if acknowledged && ended {
                return matches!(self.updates.has_changed(), Ok(false))
                    && !self.connection.is_closed();
            }
            tokio::task::yield_now().await;
        }
    }

    pub(super) fn started(&self) -> bool {
        self.started
    }

    fn mark_started(&mut self) {
        self.started = true;
        self.acknowledge_prompt();
    }

    fn acknowledge_prompt(&mut self) {
        if !std::mem::replace(&mut self.acknowledged, true) {
            self.turn.acknowledge_prompt();
        }
    }

    pub(super) fn finish(mut self, reason: StopReason) -> History {
        for event in self.translator.finish(reason) {
            self.turn.emit(event);
        }
        if reason == StopReason::Completed {
            self.turn
                .keep_native_tools_open(self.translator.unfinished_background());
            self.turn
                .keep_root_tools_open(self.translator.unfinished_shells());
        }
        self.translator.into_history()
    }

    async fn output(
        &mut self,
        line: &[u8],
        cancelling: bool,
    ) -> Result<Option<(StopReason, Option<crate::driver::DriverError>)>, Error> {
        self.mark_started();
        let Ok(value) = serde_json::from_slice::<Value>(line) else {
            self.notice(format_args!("invalid JSON"));
            return Ok(None);
        };
        if value["session_id"]
            .as_str()
            .is_some_and(|id| id != self.session_id)
            && (value["type"] == "conversation_reset"
                || !value["task_id"].is_null()
                || !value["parent_tool_use_id"].is_null()
                || !value["agent_id"].is_null())
        {
            return Ok(None);
        }
        let Translation {
            events,
            notices,
            action,
            ..
        } = self.translator.translate(&value);
        if !events.is_empty() || matches!(action, Some(Action::Permission(_) | Action::Question(_)))
        {
            self.progress.received(self.turn);
        }
        for notice in notices {
            self.notice(format_args!("{notice}"));
        }
        for event in events {
            self.turn.emit(event);
        }
        match action {
            Some(Action::End { reason, detail }) => return Ok(Some((reason, detail))),
            Some(Action::Permission(request)) => {
                if !cancelling && let Some(tool) = request.avcode_tool(self.tool_server) {
                    self.connection
                        .send(protocol::allow_permission(&request))
                        .await?;
                    self.turn
                        .emit(ThreadEvent::ToolServerPermissionAllowed { tool: tool.into() });
                } else if cancelling || self.permissions.len() >= MAX_PERMISSIONS {
                    self.connection
                        .send(protocol::deny_permission(&request.request_id))
                        .await?;
                    let status = if cancelling {
                        ToolStatus::Stopped
                    } else {
                        ToolStatus::Declined
                    };
                    self.finish_permission_tool(
                        &request.tool_call,
                        request.subagent.as_deref(),
                        status,
                    );
                } else {
                    self.request_permission(request);
                }
            }
            Some(Action::PermissionWithdrawn(id)) => {
                self.withdraw_permission(&id);
                self.questions.withdraw(self.turn, &id);
            }
            Some(Action::Question(ask)) => {
                self.ask_question(ask, cancelling).await?;
            }
            Some(Action::UnsupportedControl(id)) => {
                self.connection
                    .send(protocol::unsupported_control(&id))
                    .await?;
            }
            None => {}
        }
        Ok(None)
    }

    fn request_permission(&mut self, request: Permission) {
        let details = request.details();
        let reply = self.turn.request_permission_with_details(
            request.tool_call.clone(),
            protocol::permission_options(details.grant.is_some()),
            Some(request.request_id.clone()),
            details,
        );
        let key = request.request_id.clone();
        let tool = request.tool_call.clone();
        let subagent = request.subagent.clone();
        let handle = self.replies.spawn(async move { (request, reply.await) });
        self.permissions.insert(
            key,
            PendingPermission {
                handle,
                tool,
                subagent,
            },
        );
    }

    fn withdraw_permission(&mut self, id: &str) {
        if let Some(pending) = self.permissions.remove(id) {
            pending.handle.abort();
            self.turn.withdraw_permission(id.to_owned());
            self.finish_permission_tool(
                &pending.tool,
                pending.subagent.as_deref(),
                ToolStatus::Stopped,
            );
        }
    }

    fn finish_permission_tool(
        &mut self,
        tool: &ToolCallId,
        subagent: Option<&str>,
        status: ToolStatus,
    ) {
        if let Some(update) = self.translator.finish_permission(tool, subagent, status) {
            self.turn.emit(update);
        }
    }

    fn notice(&mut self, notice: std::fmt::Arguments<'_>) {
        if self.notices < MAX_NOTICES {
            self.notices += 1;
            log::debug!("Claude Code: {notice}");
        }
    }
}

struct PendingPermission {
    handle: AbortHandle,
    tool: ToolCallId,
    subagent: Option<String>,
}

async fn next_frame(
    queued: &mut VecDeque<Frame>,
    frames: &mut mpsc::Receiver<Frame>,
) -> Option<Frame> {
    match queued.pop_front() {
        Some(frame) => Some(frame),
        None => frames.recv().await,
    }
}
