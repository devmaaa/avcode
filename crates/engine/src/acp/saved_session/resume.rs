//! Services current child updates and callbacks while resume is pending.

use crate::driver::reply_wait::ReplyWait;
use serde_json::Value;

use crate::driver::Turn;

use super::super::connection::{CONTROL_WAIT, inactive};
use super::super::late::decisions::Request;
use super::super::protocol::{self, Frame, Id};
use super::super::translate::native::session_id;
use super::{Connection, Error, Inbox, RESUME, Setup};

impl Setup {
    pub(super) async fn resume(
        &mut self,
        connection: &mut Connection,
        inbox: &mut Inbox,
        params: Value,
        root: &str,
        turn: &Turn,
    ) -> Result<Value, Error> {
        let expected = Id::Number(connection.request(RESUME, params).await?);
        let mut wait = ReplyWait::new(
            Some(turn),
            CONTROL_WAIT,
            "Antigravity to resume its session",
        );
        loop {
            let message = tokio::select! {
                biased;
                reply = self.decisions.answer(), if !self.decisions.is_empty() => {
                    connection.send(reply).await?;
                    wait.received(Some(turn));
                    continue;
                }
                frame = inbox.receive_output(connection, turn) => frame?,
                () = wait.expires(Some(turn)), if self.decisions.is_empty() => {
                    return Err(Error::TimedOut(RESUME));
                }
            };
            wait.received(Some(turn));
            match inbox.frame(&message) {
                Some(Frame::Response { id, result }) if id == expected => {
                    return result
                        .cloned()
                        .map_err(|code| Error::rpc(RESUME, code, &message));
                }
                Some(Frame::Notification {
                    method: protocol::UPDATE,
                    params,
                }) => {
                    self.observe(root, RESUME, params);
                }
                Some(Frame::Request {
                    id,
                    method: method @ (protocol::PERMISSION | protocol::ELICITATION),
                    params,
                }) if session_id(params).is_some_and(|child| self.subagents.contains(child)) => {
                    self.resume_callback(connection, inbox, root, (id, method, params), turn)
                        .await?;
                }
                Some(Frame::Notification {
                    method: protocol::WITHDRAW,
                    params,
                }) => {
                    if let Some(id) = params.get("requestId").and_then(Id::parse) {
                        turn.withdraw_permission(id.key());
                        turn.withdraw_question(id.key());
                    }
                }
                Some(frame) => {
                    if let Some(reply) = inactive(frame, inbox) {
                        connection.send(reply).await?;
                    }
                }
                None if protocol::addresses_response(&message, &expected) => {
                    return Err(Error::InvalidReply(RESUME));
                }
                None => {
                    if let Some(reply) = protocol::invalid_callback(&message) {
                        connection.send(reply).await?;
                    }
                }
            }
        }
    }
    async fn resume_callback(
        &mut self,
        connection: &Connection,
        inbox: &mut Inbox,
        root: &str,
        (id, method, params): (Id, &str, &Value),
        turn: &Turn,
    ) -> Result<(), Error> {
        // The announcement must precede review of its request.
        self.published = true;
        for event in self.announcements.drain(..) {
            turn.emit(event);
        }
        match self.decisions.request(
            (root, &mut self.translator, &mut self.subagents),
            id,
            method,
            params,
        ) {
            Request::Ask(decision) => turn.request_setup_decision(*decision),
            Request::Refuse(reply, event) => {
                if let Some(event) = event {
                    turn.emit(*event);
                }
                connection.send(reply).await?;
            }
            Request::Duplicate => {
                inbox.notice("ignored a duplicate pending resume callback");
            }
        }
        Ok(())
    }
}
