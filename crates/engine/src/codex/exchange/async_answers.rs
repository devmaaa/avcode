//! Sends a saved asynchronous question reply to the current Codex turn.

use serde_json::json;

use super::super::async_questions::{Reply, not_sent, unconfirmed};
use super::{Error, Exchange, Message, receipt};

pub(super) struct Steering {
    request: u64,
    client: String,
    dismissed: bool,
}

impl Exchange<'_> {
    pub(super) fn can_steer(&self) -> bool {
        self.steering.is_none() && self.cancel_deadline.is_none()
    }

    pub(super) fn steer_async_answer(&mut self, reply: &Reply) -> Result<(), Error> {
        let client = uuid::Uuid::new_v4().to_string();
        let (request, message) = self.connection.request(
            "turn/steer",
            json!({
                "threadId": self.thread,
                "expectedTurnId": self.translator.turn_id(),
                "clientUserMessageId": client,
                "input": [{"type":"text", "text": reply.text, "text_elements": []}],
            }),
        );
        if let Err(error) = self.writes.send(message) {
            self.turn.emit(not_sent(reply.dismissed));
            return Err(error.into());
        }
        self.steering = Some(Steering {
            request,
            client,
            dismissed: reply.dismissed,
        });
        Ok(())
    }

    pub(super) fn observe_steering(&mut self, message: &Message) {
        let Some(steering) = &self.steering else {
            return;
        };
        if receipt::recorded(
            message,
            self.thread,
            self.translator.turn_id(),
            &steering.client,
        ) {
            self.steering = None;
        } else if matches!(message, Message::Response { id, result: Err(_) } if *id == steering.request)
        {
            self.end_steering();
        }
    }

    pub(super) fn end_steering(&mut self) {
        if let Some(steering) = self.steering.take() {
            self.turn.emit(unconfirmed(steering.dismissed));
        }
    }
}
