//! Starts a Codex turn and retains frames until its root identity is confirmed.

use std::time::Duration;

use serde_json::Value;

use crate::driver::reply_wait::ReplyWait;
use crate::event_delivery::serialized_size;
use crate::harness_process::{Writes, with_writer};
use tokio::time::{Instant, timeout_at};

use super::super::choice;
use super::{
    Connection, Error, Frames, Message, Notices, RPC_WAIT, Turn, TurnLimits, approval, identity,
    next_output, should_interrupt, startup, stop_requested, translate,
};

pub(in crate::codex) async fn request(
    connection: &mut Connection,
    frames: &mut Frames,
    turn: &Turn,
    method: &'static str,
    params: Value,
) -> Result<Value, Error> {
    let (id, message) = connection.request(method, params);
    let write = connection.send_turn(message, turn.output_budget());
    let response = wait_response(connection, frames, id, method, None, turn);
    with_writer(write, response).await
}

pub(super) async fn before_timeout<T>(
    turn: &Turn,
    method: &'static str,
    reply: impl Future<Output = Result<T, Error>>,
) -> Result<T, Error> {
    let deadline = turn.silence_now() + RPC_WAIT;
    tokio::select! {
        biased;
        result = reply => result,
        () = turn.silence_until(Some(deadline)) => Err(Error::Timeout(method)),
    }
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
    let (window, description) = reply_rule(method);
    let mut wait = ReplyWait::new(Some(turn), window, description);
    let mut activity = connection.activity.clone();
    activity.mark_unchanged();
    let mut writes = Writes::new(
        connection.process.input.clone(),
        RPC_WAIT,
        turn.output_budget(),
    );
    loop {
        let message = tokio::select! {
            biased;
            result = writes.ended() => {
                result.map_err(Error::from)?;
                return Err(Error::ReaderStopped);
            }
            message = next_output(connection, frames, turn) => message?,
            Ok(()) = activity.changed() => {
                wait.received(Some(turn));
                continue;
            }
            () = wait.expires(Some(turn)) => return Err(Error::Timeout(method)),
        };
        activity.mark_unchanged();
        wait.received(Some(turn));
        match message {
            Message::Response { id: reply, result } if reply == id => {
                writes.finish().await?;
                return result.map_err(|error| Error::rpc(method, &error));
            }
            message => {
                if let Some(early) = &mut early
                    && translate::can_arrive_before_reply(&message, early.thread)
                {
                    let Some(overflow) = early.retain(message) else {
                        continue;
                    };
                    turn.note_incomplete_output(
                        "Some Codex output arrived before avcode could verify which turn it belonged to. Its output is incomplete.",
                    );
                    if matches!(overflow, Message::Request { .. }) {
                        setup_message(connection, turn, &writes, &mut notices, overflow)?;
                    }
                } else {
                    setup_message(connection, turn, &writes, &mut notices, message)?;
                }
            }
        }
    }
}

fn reply_rule(method: &str) -> (Duration, &'static str) {
    match method {
        "turn/start" => (RPC_WAIT, "Codex to confirm the turn"),
        "thread/start" | "thread/resume" => (RPC_WAIT, "Codex to open its session"),
        "model/list" => (Duration::from_secs(1), "the Codex model catalogue"),
        "thread/items/list" => (Duration::from_millis(300), "Codex to check wake receipts"),
        _ => (RPC_WAIT, "a Codex reply"),
    }
}

fn setup_message(
    connection: &mut Connection,
    turn: &Turn,
    writes: &Writes,
    notices: &mut Notices,
    message: Message,
) -> Result<(), Error> {
    match message {
        Message::Request { id, method, params } => {
            notices.log("declined a server request before a turn was confirmed");
            if let Some(event) = super::super::late::outside_notice(&method) {
                turn.emit(event);
            }
            writes.send(approval::outside_reply(&id, &method, &params))?;
        }
        Message::Notification { method, params } if method == startup::METHOD => {
            connection.startup.pending.push(&params);
        }
        Message::Notification { method, params } if method == startup::HOOK_COMPLETED => {
            connection.startup.pending.push_hook(&params);
        }
        Message::Notification { .. } => notices.log("ignored a notification during setup"),
        Message::Response { .. } => {}
    }
    Ok(())
}

pub(super) struct Early<'a> {
    thread: &'a str,
    messages: &'a mut Vec<Message>,
    bytes: usize,
}

impl<'a> Early<'a> {
    pub(super) fn new(thread: &'a str, messages: &'a mut Vec<Message>) -> Self {
        let bytes = messages.iter().map(message_size).sum();
        Self {
            thread,
            messages,
            bytes,
        }
    }

    fn retain(&mut self, message: Message) -> Option<Message> {
        let bytes = message_size(&message);
        // A frame waiting for identity cannot be saved yet. Keep a bounded
        // prefix and continue looking for the reply on the same pipe.
        if self.messages.len() >= 128 || self.bytes.saturating_add(bytes) > 4 * 1024 * 1024 {
            return Some(message);
        }
        self.bytes += bytes;
        self.messages.push(message);
        None
    }
}

fn message_size(message: &Message) -> usize {
    match message {
        Message::Notification { method, params } | Message::Request { method, params, .. } => {
            method.len().saturating_add(serialized_size(params))
        }
        Message::Response { .. } => 0,
    }
}

/// Starts the turn. When Codex refuses a request that carries a model
/// choice, the refusal is recorded and the turn starts once more without it.
pub(super) async fn start(
    connection: &mut Connection,
    turn: &Turn,
    frames: &mut Frames,
    mut params: Value,
    early: Early<'_>,
    limits: TurnLimits<'_>,
) -> Result<(String, Option<Instant>, bool), Error> {
    let Early {
        thread, messages, ..
    } = early;
    let staged = messages.len();
    let first = start_once(
        connection,
        turn,
        frames,
        params.clone(),
        Early::new(thread, messages),
        limits,
    )
    .await;
    let result = match first {
        Err(Error::ChoiceRejected)
            if messages.len() == staged && !should_interrupt(turn, limits.mode) =>
        {
            match choice::withdraw(&mut params, turn.model_choice()) {
                Some(refusal) => {
                    turn.emit(refusal);
                    let early = Early::new(thread, messages);
                    start_once(connection, turn, frames, params.clone(), early, limits).await
                }
                None => first,
            }
        }
        result => result,
    };
    if result.is_ok() {
        connection.choices.accepted(&params, turn.model_choice());
    } else if let Some(root) = identity(&params, "rootTurnId") {
        preserve_owned_notifications(
            turn,
            thread,
            root,
            identity(&params, "clientUserMessageId"),
            messages,
        )
        .await;
    }
    result
}

async fn preserve_owned_notifications(
    turn: &Turn,
    thread: &str,
    root: &str,
    client: Option<&str>,
    messages: &mut Vec<Message>,
) {
    let id = messages.iter().find_map(|message| {
        let Message::Notification { method, params } = message else {
            return None;
        };
        let started = &params["turn"];
        (method == "turn/started"
            && identity(params, "threadId") == Some(thread)
            && identity(started, "rootTurnId") == Some(root))
        .then(|| identity(started, "id"))
        .flatten()
    });
    let Some(id) = id else { return };
    let mut translator = translate::Translator::new(thread.to_owned(), id.to_owned());
    if client.is_some_and(|client| {
        messages
            .iter()
            .any(|message| super::receipt::recorded(message, thread, id, client))
    }) {
        turn.acknowledge_prompt();
    }
    for message in messages.drain(..) {
        if matches!(message, Message::Notification { .. }) {
            turn.output_ready().await;
            turn.emit_frame(translator.translate(message).events);
        }
    }
}

async fn start_once(
    connection: &mut Connection,
    turn: &Turn,
    frames: &mut Frames,
    params: Value,
    early: Early<'_>,
    limits: TurnLimits<'_>,
) -> Result<(String, Option<Instant>, bool), Error> {
    let mut cancel_deadline = None;
    let root = identity(&params, "rootTurnId")
        .ok_or(Error::Protocol("turn/start"))?
        .to_owned();
    let client = identity(&params, "clientUserMessageId").map(str::to_owned);
    let (id, message) = connection.request("turn/start", params);
    let result = {
        let reply = async {
            turn.may_write_prompt().await.map_err(Error::Saving)?;
            if should_interrupt(turn, limits.mode) {
                turn.prompt_not_written();
                return Err(Error::Timeout("turn/start"));
            }
            let write = connection.send_turn(message, turn.output_budget());
            let write = async {
                write.await.inspect_err(|error| {
                    if matches!(error, Error::Unsent(_)) {
                        turn.prompt_not_written();
                    }
                })
            };
            let response = wait_response(connection, frames, id, "turn/start", Some(early), turn);
            with_writer(write, response).await
        };
        tokio::pin!(reply);
        let mut modes = turn.permission_mode_updates();
        tokio::select! {
            biased;
            result = &mut reply => result,
            () = stop_requested(turn, &mut modes, limits.mode) => {
                turn.allow_stop_output();
                let deadline = Instant::now() + limits.interrupt_grace;
                cancel_deadline = Some(deadline);
                timeout_at(deadline, reply).await.map_err(|_| Error::Timeout("turn/start"))?
            }
        }?
    };
    let id = identity(&result["turn"], "id").ok_or(Error::Protocol("turn/start"))?;
    // A steer ignores our root id and returns the active turn's root id.
    match identity(&result["turn"], "rootTurnId") {
        Some(returned) if returned == root => {}
        Some(_) => return Err(Error::AlreadyRunning),
        None => return Err(Error::Protocol("turn/start")),
    }
    for event in connection
        .reported
        .observe(&result["turn"]["model"], &result["turn"]["effort"])
    {
        turn.emit(event);
    }
    let acknowledged = client
        .as_deref()
        .is_some_and(|client| super::receipt::snapshot(&result["turn"], id, client));
    if acknowledged {
        turn.acknowledge_prompt();
    }
    Ok((id.to_owned(), cancel_deadline, acknowledged))
}
