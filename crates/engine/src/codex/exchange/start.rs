//! Starts a Codex turn and retains frames until its root identity is confirmed.

use serde_json::Value;
use tokio::time::{Instant, timeout_at};

use super::super::choice;
use super::{
    Connection, Error, Frames, Message, Notices, RPC_WAIT, Turn, TurnLimits, approval, identity,
    should_interrupt, startup, stop_requested, translate,
};

pub(in crate::codex) async fn request(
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
                            if let Some(event) = super::super::late::outside_notice(&method) {
                                turn.emit(event);
                            }
                            connection
                                .send(approval::outside_reply(&id, &method, &params))
                                .await?;
                        }
                        Message::Notification { method, params } if method == startup::METHOD => {
                            connection.startup.pending.push(&params);
                        }
                        Message::Notification { method, params }
                            if method == startup::HOOK_COMPLETED =>
                        {
                            connection.startup.pending.push_hook(&params);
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

pub(super) struct Early<'a> {
    pub(super) thread: &'a str,
    pub(super) messages: &'a mut Vec<Message>,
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
    let Early { thread, messages } = early;
    let staged = messages.len();
    let first = start_once(
        connection,
        turn,
        frames,
        params.clone(),
        Early {
            thread,
            messages: &mut *messages,
        },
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
                    let early = Early {
                        thread,
                        messages: &mut *messages,
                    };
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
        );
    }
    result
}

fn preserve_owned_notifications(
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
            for event in translator.translate(message).events {
                turn.emit(event);
            }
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
            connection.send_turn(message).await.inspect_err(|error| {
                if matches!(error, Error::Unsent(_)) {
                    turn.prompt_not_written();
                }
            })?;
            wait_response(connection, frames, id, "turn/start", Some(early), turn).await
        };
        let reply = tokio::time::timeout(RPC_WAIT, reply);
        tokio::pin!(reply);
        let mut modes = turn.permission_mode_updates();
        tokio::select! {
            biased;
            result = &mut reply => result,
            () = stop_requested(turn, &mut modes, limits.mode) => {
                let deadline = Instant::now() + limits.interrupt_grace;
                cancel_deadline = Some(deadline);
                timeout_at(deadline, reply).await.map_err(|_| Error::Timeout("turn/start"))?
            }
        }
        .map_err(|_| Error::Timeout("turn/start"))??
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
