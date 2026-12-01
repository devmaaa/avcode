//! Exchanges one prompt, continuing to read while permissions are pending.

use std::time::Duration;

use avcode_events::{PermissionMode, StopReason, ThreadEvent, Usage};
use serde_json::Value;
use tokio::sync::watch;
use tokio::time::{Instant, timeout, timeout_at};

use crate::driver::Turn;
use crate::question_notice::{QuestionProblem, looks_secret};
use crate::question_replies::QuestionReplies;

use super::connection::{CONTROL_WAIT, Connection, Inbox, inactive};
use super::error::Error;
use super::mode::{Change, Names, Offer};
use super::permission::{self, Pending};
use super::protocol::{self, Frame, Id, PROMPT};
use super::questions;
use super::translate::native::{Subagents, session_id};
use super::translate::{Translator, Update};

mod elicitation;
mod receipt;

pub(super) struct Exchange<'a> {
    session: &'a str,
    turn: &'a Turn,
    translator: Translator,
    subagents: &'a mut Subagents,
    permissions: Pending,
    questions: QuestionReplies<Id, questions::Reply>,
    native_refusal: Option<String>,
    mode_updates: watch::Receiver<PermissionMode>,
    names: Names,
    offer: &'a mut Offer,
    mode_request: Option<(Change, Instant)>,
    cancel_at: Option<Instant>,
    prompt_accepted: bool,
    usage: Usage,
    last_usage: Usage,
}

impl<'a> Exchange<'a> {
    pub(super) fn new(
        session: &'a str,
        names: Names,
        offer: &'a mut Offer,
        subagents: &'a mut Subagents,
        turn: &'a Turn,
    ) -> Self {
        Self {
            session,
            turn,
            translator: Translator::default(),
            subagents,
            permissions: Pending::default(),
            questions: QuestionReplies::default(),
            native_refusal: None,
            mode_updates: turn.permission_mode_updates(),
            names,
            offer,
            mode_request: None,
            cancel_at: None,
            prompt_accepted: false,
            usage: Usage::default(),
            last_usage: Usage::default(),
        }
    }

    pub(super) async fn run(
        &mut self,
        connection: &mut Connection,
        inbox: &mut Inbox,
        prompt: &str,
        cancel_grace: Duration,
    ) -> Result<StopReason, Error> {
        let prompt = connection
            .request(PROMPT, protocol::prompt(self.session, prompt))
            .await
            .map_err(|error| {
                if error.prompt_unsent() {
                    Error::PromptUnsent(Box::new(error))
                } else {
                    error
                }
            })?;
        let prompt = Id::Number(prompt);
        loop {
            let mode_at = self.mode_request.as_ref().map(|(_, deadline)| *deadline);
            tokio::select! {
                biased;
                () = self.turn.cancelled(), if self.cancel_at.is_none() => {
                    self.cancel(connection, cancel_grace).await?;
                }
                () = deadline(self.cancel_at) => return Err(Error::CancelTimeout),
                () = deadline(mode_at), if self.cancel_at.is_none() => {
                    return Err(Error::TimedOut("permission mode"));
                }
                changed = self.mode_updates.changed(), if self.cancel_at.is_none() => {
                    if changed.is_err() {
                        return Err(Error::ReaderStopped);
                    }
                    self.adjust_mode(connection).await?;
                }
                reply = self.permissions.answer(), if !self.permissions.is_empty() => {
                    connection.send(reply).await?;
                }
                (id, reply, outcome) = self.questions.next() => {
                    Self::send_question(connection, &id, reply, outcome).await?;
                }
                message = inbox.receive(connection) => {
                    let message = message?;
                    let reason = self.message(connection, inbox, &prompt, &message).await?;
                    if let Some(reason) = self.after_frame(connection, inbox, reason, cancel_grace).await? {
                        return Ok(reason);
                    }
                }
            }
        }
    }

    async fn after_frame(
        &mut self,
        connection: &mut Connection,
        inbox: &mut Inbox,
        reason: Option<StopReason>,
        grace: Duration,
    ) -> Result<Option<StopReason>, Error> {
        if self.native_refusal.is_some() && self.cancel_at.is_none() {
            self.cancel(connection, grace).await?;
        }
        let Some(reason) = reason else {
            return Ok(None);
        };
        let reason = self.finish_prompt(connection, inbox, reason, grace).await?;
        self.native_refusal
            .take()
            .map_or(Ok(Some(reason)), |question| {
                Err(Error::NativeQuestion(question))
            })
    }

    async fn finish_prompt(
        &mut self,
        connection: &mut Connection,
        inbox: &mut Inbox,
        reason: StopReason,
        grace: Duration,
    ) -> Result<StopReason, Error> {
        let turn = self.turn;
        let cancelled_at = self.cancel_at;
        let settle = async {
            self.close_requests(connection).await?;
            self.settle_mode(connection, inbox).await
        };
        tokio::pin!(settle);
        if let Some(at) = cancelled_at {
            timeout_at(at, &mut settle)
                .await
                .map_err(|_| Error::CancelTimeout)??;
        } else {
            tokio::select! {
                result = &mut settle => result?,
                () = turn.cancelled() => {
                    timeout(grace, &mut settle).await.map_err(|_| Error::CancelTimeout)??;
                }
            }
        }
        Ok(reason)
    }

    async fn settle_mode(
        &mut self,
        connection: &mut Connection,
        inbox: &mut Inbox,
    ) -> Result<(), Error> {
        while let Some((_, at)) = &self.mode_request {
            let message = tokio::select! {
                biased;
                () = tokio::time::sleep_until(*at) => return Err(Error::TimedOut("permission mode")),
                message = inbox.receive(connection) => message?,
            };
            match inbox.frame(&message) {
                Some(Frame::Response { id, result }) => {
                    self.mode_response(connection, inbox, &id, result).await?;
                }
                Some(Frame::Notification {
                    method: protocol::UPDATE,
                    params,
                }) if matches!(
                    params["update"]["sessionUpdate"].as_str(),
                    Some("current_mode_update" | "config_option_update")
                ) =>
                {
                    self.notification(connection, inbox, protocol::UPDATE, params)
                        .await?;
                }
                Some(frame) => {
                    if let Some(reply) = inactive(frame, inbox) {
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
        Ok(())
    }

    async fn cancel(&mut self, connection: &Connection, grace: Duration) -> Result<(), Error> {
        let deadline = Instant::now() + grace;
        self.cancel_at = Some(deadline);
        timeout_at(deadline, async {
            connection.send(protocol::cancel(self.session)).await?;
            self.close_requests(connection).await
        })
        .await
        .map_err(|_| Error::CancelTimeout)?
    }

    async fn close_requests(&mut self, connection: &Connection) -> Result<(), Error> {
        self.close_questions(connection).await?;
        for reply in self.permissions.cancel(self.turn) {
            connection.send(reply).await?;
        }
        Ok(())
    }

    async fn message(
        &mut self,
        connection: &mut Connection,
        inbox: &mut Inbox,
        prompt: &Id,
        message: &Value,
    ) -> Result<Option<StopReason>, Error> {
        match inbox.frame(message) {
            Some(Frame::Response { id, result }) if id == *prompt => {
                if result == Err(protocol::REQUEST_CANCELLED) && self.cancel_at.is_some() {
                    self.acknowledge_prompt();
                    return Ok(Some(StopReason::Cancelled));
                }
                let result = result.map_err(|code| Error::rpc(PROMPT, code, message))?;
                let reason = self.prompt_response(inbox, result)?;
                self.acknowledge_prompt();
                return Ok(Some(reason));
            }
            Some(Frame::Response { id, result }) => {
                self.mode_response(connection, inbox, &id, result).await?;
            }
            Some(Frame::Request { id, method, params }) => {
                if method == protocol::ELICITATION {
                    self.elicitation(connection, inbox, id, params).await?;
                    return Ok(None);
                }
                if let Some(question) = self.native_question(&id, method, params) {
                    connection.send(permission::cancelled(&id)).await?;
                    let question = if looks_secret(&question) {
                        let subagent = session_id(params)
                            .filter(|session| *session != self.session)
                            .map(str::to_owned);
                        self.turn
                            .emit(QuestionProblem::Secret.notice("Antigravity", subagent));
                        "a question about a secret".into()
                    } else {
                        question
                    };
                    self.native_refusal = Some(question);
                    return Ok(None);
                }
                if let Some(reply) = self.request(inbox, id, method, params) {
                    connection.send(reply).await?;
                }
            }
            Some(Frame::UnsupportedRequestId(id)) => {
                connection
                    .send(protocol::unsupported_request_id(id))
                    .await?;
            }
            Some(Frame::Notification { method, params }) => {
                if method == protocol::UPDATE
                    && session_id(params) == Some(self.session)
                    && receipt::belongs_to_prompt(&params["update"])
                {
                    self.acknowledge_prompt();
                }
                self.notification(connection, inbox, method, params).await?;
            }
            None => {
                if let Some(reply) = protocol::invalid_callback(message) {
                    connection.send(reply).await?;
                }
            }
        }
        Ok(None)
    }

    fn prompt_response(&mut self, inbox: &mut Inbox, result: &Value) -> Result<StopReason, Error> {
        let usage = &result["usage"];
        self.record_usage(&Usage {
            input_tokens: usage["inputTokens"].as_u64(),
            output_tokens: usage["outputTokens"].as_u64(),
            total_tokens: usage["totalTokens"].as_u64(),
            ..Usage::default()
        });
        if result["stopReason"] == "error" {
            inbox.notice("ACP prompt reported a failure");
            return Err(Error::PromptFailed);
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

    fn native_question(&self, id: &Id, method: &str, params: &Value) -> Option<String> {
        if method == protocol::PERMISSION
            && self.cancel_at.is_none()
            && !self.permissions.contains(id)
            && session_id(params)
                .is_some_and(|session| session == self.session || self.subagents.contains(session))
        {
            permission::native_question(params)
        } else {
            None
        }
    }

    fn request(
        &mut self,
        inbox: &mut Inbox,
        id: Id,
        method: &str,
        params: &Value,
    ) -> Option<Value> {
        if method != protocol::PERMISSION {
            return Some(protocol::method_not_found(&id));
        }
        let Some(session) = session_id(params) else {
            return Some(permission::cancelled(&id));
        };
        let translator = if session == self.session {
            &mut self.translator
        } else if let Some(translator) = self.subagents.permission_translator(session) {
            translator
        } else {
            return Some(permission::cancelled(&id));
        };
        let cancelling = self.cancel_at.is_some();
        let child = (session != self.session).then_some(session);
        let (reply, drift) =
            self.permissions
                .request(self.turn, translator, id, (params, child), cancelling);
        if drift || protocol::has_extra(params, &["sessionId", "toolCall", "options"]) {
            inbox.notice("ignored unknown or invalid permission fields");
        }
        reply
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
                for event in activity.events {
                    self.turn.emit(event);
                }
                if let Some(id) = activity.cancelled {
                    self.questions
                        .withdraw_matching(self.turn, |reply| reply.session == id);
                    for reply in self.permissions.cancel_child(self.turn, &id) {
                        connection.send(reply).await?;
                    }
                }
            }
            protocol::WITHDRAW => {
                if let Some(id) = params.get("requestId").and_then(Id::parse) {
                    self.questions.withdraw(self.turn, &id);
                    if let Some(reply) = self.permissions.withdraw(self.turn, &id) {
                        connection.send(reply).await?;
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
                self.offer.apply_configuration(value)?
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
            let change = self.offer.change(connection, self.session, target).await?;
            self.mode_request = Some((change, Instant::now() + CONTROL_WAIT));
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
