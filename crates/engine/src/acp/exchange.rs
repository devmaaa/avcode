//! Exchanges one prompt, continuing to read while permissions are pending.

use std::time::Duration;

use avcode_events::{PermissionMode, StopReason, ThreadEvent, Usage};
use serde_json::Value;
use tokio::sync::watch;
use tokio::time::Instant;

use crate::driver::{
    Turn,
    progress::Progress,
    reply_wait::{self, ReplyWait},
};
use crate::harness_process::Writes;
use crate::question_replies::QuestionReplies;

use super::choice::Choices;
use super::connection::{CONTROL_WAIT, Connection, Inbox, WRITE_WAIT};
use super::error::Error;
use super::mode::{Change, Names, Offer};
use super::permission::Pending;
use super::protocol::{self, Frame, Id, PROMPT};
use super::questions;
use super::translate::native::{Subagents, session_id};
use super::translate::{Translator, Update};

mod elicitation;
mod permissions;
mod receipt;
mod settlement;

pub(super) struct Exchange<'a> {
    writes: Writes,
    session: &'a str,
    turn: &'a Turn,
    translator: Translator,
    subagents: &'a mut Subagents,
    permissions: Pending,
    questions: QuestionReplies<Id, questions::Reply>,
    mode_updates: watch::Receiver<PermissionMode>,
    names: Names,
    offer: &'a mut Offer,
    choices: &'a mut Choices,
    reporter: Option<&'a crate::catalogue::Reporter>,
    mode_request: Option<(Change, ReplyWait)>,
    cancel_at: Option<Instant>,
    prompt_wait: Option<ReplyWait>,
    prompt_accepted: bool,
    progress: Progress,
    usage: Usage,
    last_usage: Usage,
}

impl<'a> Exchange<'a> {
    pub(super) fn new(
        session: &'a str,
        names: Names,
        (offer, choices): (&'a mut Offer, &'a mut Choices),
        subagents: &'a mut Subagents,
        (turn, connection): (&'a Turn, &Connection),
        reporter: Option<&'a crate::catalogue::Reporter>,
    ) -> Self {
        Self {
            writes: Writes::new(
                connection.process.input.clone(),
                WRITE_WAIT,
                turn.output_budget(),
            ),
            session,
            turn,
            translator: Translator::default(),
            subagents,
            permissions: Pending::default(),
            questions: QuestionReplies::default(),
            mode_updates: turn.permission_mode_updates(),
            names,
            offer,
            choices,
            reporter,
            mode_request: None,
            cancel_at: None,
            prompt_wait: None,
            prompt_accepted: false,
            progress: Progress::new(),
            usage: Usage::default(),
            last_usage: Usage::default(),
        }
    }

    pub(super) fn with_translator(mut self, translator: Translator) -> Self {
        self.translator = translator;
        self
    }

    pub(super) fn into_translator(mut self, keep: bool, turn: &Turn) -> Translator {
        turn.emit_frame(self.translator.settle_tool_output(None));
        turn.emit_frame(self.subagents.settle_tool_output(None));
        if keep {
            for event in self.translator.mark_background() {
                turn.emit(event);
            }
            turn.keep_root_tools_open(self.translator.running_tools());
            let ids = self.subagents.running();
            if !ids.is_empty() {
                turn.emit(ThreadEvent::NativeWorkContinues { ids: ids.clone() });
                turn.keep_native_tools_open(ids);
            }
        }
        self.translator
    }

    pub(super) async fn run_deferred(
        &mut self,
        connection: &mut Connection,
        inbox: &mut Inbox,
        prompt: &str,
        grace: Duration,
        deferred: &mut std::collections::VecDeque<Value>,
    ) -> Result<StopReason, Error> {
        while let Some(message) = deferred.pop_front() {
            self.turn.output_ready().await;
            self.message(connection, inbox, None, &message).await?;
        }
        while !self.permissions.is_empty()
            || !self.questions.is_empty()
            || self.mode_request.is_some()
        {
            self.read_prompt(connection, inbox, None, grace).await?;
            if self.cancel_at.is_some() {
                return Ok(StopReason::Cancelled);
            }
        }
        self.run(connection, inbox, prompt, grace).await
    }

    pub(super) async fn run(
        &mut self,
        connection: &mut Connection,
        inbox: &mut Inbox,
        prompt: &str,
        cancel_grace: Duration,
    ) -> Result<StopReason, Error> {
        self.translator.begin_prompt();
        self.turn.may_write_prompt().await.map_err(Error::Engine)?;
        if self.turn.is_cancelled() {
            self.turn.prompt_not_written();
            return Ok(StopReason::Cancelled);
        }
        let (id, write) = connection.prepare_request(
            PROMPT,
            protocol::prompt(self.session, prompt),
            self.turn.output_budget(),
        );
        let turn = self.turn;
        let write = async {
            write.await.map_err(|error| {
                if error.prompt_unsent() {
                    turn.prompt_not_written();
                    Error::PromptUnsent(Box::new(error))
                } else {
                    error
                }
            })
        };
        let output = self.read_until_prompt_end(connection, inbox, Id::Number(id), cancel_grace);
        crate::harness_process::with_writer(write, output).await
    }

    async fn read_until_prompt_end(
        &mut self,
        connection: &mut Connection,
        inbox: &mut Inbox,
        prompt: Id,
        cancel_grace: Duration,
    ) -> Result<StopReason, Error> {
        self.progress.received(self.turn);
        self.prompt_wait = Some(ReplyWait::new(
            Some(self.turn),
            Duration::from_secs(60 * 60),
            "Antigravity to finish the prompt",
        ));
        loop {
            if let Some(reason) = self
                .read_prompt(connection, inbox, Some(&prompt), cancel_grace)
                .await?
            {
                return self
                    .finish_prompt(connection, inbox, reason, cancel_grace)
                    .await;
            }
        }
    }

    async fn read_prompt(
        &mut self,
        connection: &mut Connection,
        inbox: &mut Inbox,
        prompt: Option<&Id>,
        grace: Duration,
    ) -> Result<Option<StopReason>, Error> {
        let quiet_at = self.progress.deadline(
            self.turn,
            !self.permissions.is_empty() || !self.questions.is_empty(),
        );
        let mode_wait = self.mode_request.as_mut().map(|(_, wait)| wait);
        tokio::select! {
            biased;
            () = self.turn.cancelled(), if self.cancel_at.is_none() => {
                self.cancel(grace).await?;
            }
            () = self.turn.silence_until(quiet_at), if self.cancel_at.is_none() => self.progress.stalled(self.turn),
            () = deadline(self.cancel_at) => return Err(Error::CancelTimeout),


            changed = self.mode_updates.changed(), if self.cancel_at.is_none() => {
                changed.map_err(|_| Error::ReaderStopped)?;
                self.adjust_mode(connection).await?;
            }
            reply = self.permissions.answer(), if !self.permissions.is_empty() => {
                self.permission_answer(reply)?;
            }
            (id, reply, outcome) = self.questions.next() => {
                self.send_question(&id, reply, outcome)?;
            }
            result = self.writes.ended() => {
                result.map_err(Error::from)?;
                return Err(Error::ReaderStopped);
            }
            message = inbox.receive_output(connection, self.turn) => {
                let message = message.map_err(|error| {
                    if error.exited_at_usage_limit() { Error::UsageLimit(None) } else { error }
                })?;
                self.received_reply_frame();
                return self.message(connection, inbox, prompt, &message).await;
            }
            () = reply_wait::expires(self.prompt_wait.as_mut(), self.turn), if self.cancel_at.is_none() => {
                return Err(Error::CompletionUnconfirmed);
            }
            () = reply_wait::expires(mode_wait, self.turn), if self.cancel_at.is_none() => {
                return Err(Error::TimedOut("permission mode"));
            }
        }
        Ok(None)
    }

    fn received_reply_frame(&mut self) {
        if let Some(wait) = &mut self.prompt_wait {
            wait.received(Some(self.turn));
        }
        if let Some((_, wait)) = &mut self.mode_request {
            wait.received(Some(self.turn));
        }
    }

    async fn message(
        &mut self,
        connection: &mut Connection,
        inbox: &mut Inbox,
        prompt: Option<&Id>,
        message: &Value,
    ) -> Result<Option<StopReason>, Error> {
        match inbox.frame(message) {
            Some(Frame::Response { id, result }) if Some(&id) == prompt => {
                if result == Err(protocol::REQUEST_CANCELLED) && self.cancel_at.is_some() {
                    return Ok(Some(StopReason::Cancelled));
                }
                let result = result.map_err(|code| Error::rpc(PROMPT, code, message))?;
                let reason = self.prompt_response(inbox, result)?;
                if reason != StopReason::Cancelled {
                    self.acknowledge_prompt();
                }
                return Ok(Some(reason));
            }
            Some(Frame::Response { id, result }) => {
                self.mode_response(connection, inbox, &id, result).await?;
            }
            Some(Frame::Request { id, method, params }) => {
                if self.permissions.contains(&id) || self.questions.context(&id).is_some() {
                    inbox.notice("ignored a duplicate pending callback id");
                    return Ok(None);
                }
                if method == protocol::ELICITATION {
                    if session_id(params)
                        .is_some_and(|id| id == self.session || self.subagents.contains(id))
                    {
                        self.progress.received(self.turn);
                    }
                    self.elicitation(inbox, id, params)?;
                    return Ok(None);
                }
                if method == protocol::PERMISSION && questions::is_native_choice(params) {
                    self.native_choice(inbox, id, params)?;
                    return Ok(None);
                }
                if let Some(reply) = self.request(inbox, id, method, params) {
                    self.writes.send(reply)?;
                }
            }
            Some(Frame::UnsupportedRequestId(id)) => {
                self.writes.send(protocol::unsupported_request_id(id))?;
            }
            Some(Frame::Notification { method, params }) => {
                self.observe_prompt_update(method, params);
                self.notification(connection, inbox, method, params).await?;
            }
            None if prompt.is_some_and(|id| protocol::addresses_response(message, id)) => {
                return Err(Error::InvalidReply(PROMPT));
            }
            None if let Some(error) = self.invalid_mode_reply(message) => return Err(error),
            None => {
                if let Some(reply) = protocol::invalid_callback(message) {
                    self.writes.send(reply)?;
                }
            }
        }
        Ok(None)
    }

    fn invalid_mode_reply(&self, message: &Value) -> Option<Error> {
        let (change, _) = self.mode_request.as_ref()?;
        protocol::addresses_response(message, &Id::Number(change.id))
            .then_some(Error::InvalidReply(change.method))
    }

    fn prompt_response(&mut self, inbox: &mut Inbox, result: &Value) -> Result<StopReason, Error> {
        let usage = &result["usage"];
        self.record_usage(&Usage {
            input_tokens: usage["inputTokens"].as_u64(),
            output_tokens: usage["outputTokens"].as_u64(),
            total_tokens: usage["totalTokens"].as_u64(),
            ..Usage::default()
        });
        if let Some(error) = super::error::prompt_failure(result) {
            return Err(error);
        }
        let reason = protocol::stop_reason(result).ok_or(Error::InvalidReply(PROMPT))?;
        if reason == StopReason::Unknown
            || protocol::has_extra(result, &["stopReason", "usage"])
            || protocol::has_extra(usage, &["inputTokens", "outputTokens", "totalTokens"])
        {
            inbox.notice("ignored unknown fields or stop reason in the prompt response");
        }
        Ok(reason)
    }

    async fn notification(
        &mut self,
        connection: &mut Connection,
        inbox: &mut Inbox,
        method: &str,
        params: &Value,
    ) -> Result<(), Error> {
        match method {
            protocol::UPDATE
                if session_id(params) == Some(self.session)
                    && params["update"]["sessionUpdate"] != "subagent_update" =>
            {
                let (update, drift) = self.translator.translate(&params["update"]);
                if drift || protocol::has_extra(params, &["sessionId", "update"]) {
                    inbox.notice("ignored unknown or invalid session update fields");
                }
                self.update(connection, inbox, update, &params["update"])
                    .await?;
            }
            protocol::UPDATE => {
                let activity = self.subagents.update(self.session, params);
                if activity.drift {
                    inbox.notice("ignored unknown or invalid native subagent fields");
                }
                if !activity.events.is_empty() {
                    self.progress.received(self.turn);
                }
                self.turn.emit_frame(activity.events);
                if let Some(id) = activity.cancelled {
                    self.questions
                        .withdraw_matching(self.turn, |reply| reply.session == id);
                    for reply in self.permissions.cancel_child(self.turn, &id) {
                        self.writes.send(reply)?;
                    }
                }
            }
            protocol::WITHDRAW => {
                if let Some(id) = params.get("requestId").and_then(Id::parse) {
                    self.questions.withdraw(self.turn, &id);
                    if let Some(reply) = self.permissions.withdraw(self.turn, &id) {
                        self.writes.send(reply)?;
                    }
                }
            }
            "elicitation/complete" => {}
            _ => inbox.notice("ignored an unknown ACP notification"),
        }
        Ok(())
    }

    async fn update(
        &mut self,
        connection: &mut Connection,
        inbox: &mut Inbox,
        update: Option<Update>,
        value: &Value,
    ) -> Result<(), Error> {
        let changed = match update {
            Some(Update::Event(ThreadEvent::Usage(usage))) => {
                self.record_usage(&usage);
                self.emit_usage();
                false
            }
            Some(Update::Addressed { item, chunk }) => {
                self.turn.emit_frame([item, chunk]);
                false
            }
            Some(Update::Event(event)) => {
                self.turn.emit(event);
                false
            }
            Some(Update::Mode(id)) if self.cancel_at.is_none() => {
                if let Some((change, _)) = &mut self.mode_request {
                    change.observe(self.offer, self.names, value)?;
                }
                self.offer.announce_legacy(id)
            }
            Some(Update::Configuration) if self.cancel_at.is_none() => {
                if let Some((change, _)) = &mut self.mode_request {
                    change.observe(self.offer, self.names, value)?;
                }
                let changed = self.offer.apply_configuration(value)?;
                if self.choices.update(value) {
                    self.choices.publish(self.reporter);
                    self.turn.emit_frame(self.choices.reports());
                }
                changed
            }
            _ => false,
        };
        if changed {
            self.announced_mode(connection, inbox).await?;
        }
        Ok(())
    }

    async fn announced_mode(
        &mut self,
        connection: &mut Connection,
        inbox: &mut Inbox,
    ) -> Result<(), Error> {
        let id = self
            .offer
            .current
            .as_deref()
            .ok_or(Error::NoPermissionMode)?;
        if self
            .mode_request
            .as_ref()
            .is_some_and(|(change, _)| change.target.id == id)
        {
            return Ok(());
        }
        let held = self.turn.permission_mode();
        let announced = self.names.announced(id);
        // "default" can also be the harness half of an engine-enforced Read only.
        if self
            .offer
            .select(self.names, held)
            .is_none_or(|mode| mode.id != id)
        {
            if announced.is_none() {
                inbox.notice("restoring the thread's mode after an unknown ACP mode announcement");
            }
            self.turn
                .report_permission_mode(announced.unwrap_or(held))
                .await?;
        }
        self.adjust_mode(connection).await
    }

    async fn adjust_mode(&mut self, connection: &mut Connection) -> Result<(), Error> {
        if self.mode_request.is_some() {
            return Ok(());
        }
        let requested = *self.mode_updates.borrow_and_update();
        let target = self
            .offer
            .select(self.names, requested)
            .ok_or(Error::NoPermissionMode)?;
        if target.mode != requested {
            let held = self
                .turn
                .report_permission_fallback(requested, target.mode)
                .await?;
            if held != target.mode {
                return Ok(());
            }
        }
        if self.offer.current.as_deref() != Some(target.id) {
            let (change, message) = self.offer.change(connection, self.session, target);
            self.writes.send(message)?;
            let wait = ReplyWait::new(
                Some(self.turn),
                CONTROL_WAIT,
                "Antigravity to acknowledge its permission mode",
            );
            self.mode_request = Some((change, wait));
        }
        Ok(())
    }

    async fn mode_response(
        &mut self,
        connection: &mut Connection,
        inbox: &mut Inbox,
        id: &Id,
        result: Result<&Value, i64>,
    ) -> Result<(), Error> {
        let Some((change, _)) = self
            .mode_request
            .take_if(|(change, _)| &Id::Number(change.id) == id)
        else {
            inbox.notice("discarded a response without a pending request");
            return Ok(());
        };
        let result = result.map_err(|code| Error::Rpc {
            method: change.method,
            code,
        })?;
        let actual = self
            .offer
            .confirm(self.names, change.target, result, &change.observation)?;
        if self.cancel_at.is_none() && !self.turn.is_cancelled() {
            if actual < self.turn.permission_mode() && actual != change.target.mode {
                self.turn
                    .report_permission_fallback(change.target.mode, actual)
                    .await?;
            }
            self.adjust_mode(connection).await?;
        }
        Ok(())
    }

    fn record_usage(&mut self, usage: &Usage) {
        self.usage.input_tokens = usage.input_tokens.or(self.usage.input_tokens);
        self.usage.output_tokens = usage.output_tokens.or(self.usage.output_tokens);
        self.usage.total_tokens = usage.total_tokens.or(self.usage.total_tokens);
        self.usage.context_used = usage.context_used.or(self.usage.context_used);
        self.usage.context_size = usage.context_size.or(self.usage.context_size);
    }

    pub(super) fn emit_usage(&mut self) {
        if self.usage != self.last_usage {
            self.last_usage = self.usage.clone();
            self.turn.emit(ThreadEvent::Usage(self.usage.clone()));
        }
    }
}

async fn deadline(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}
