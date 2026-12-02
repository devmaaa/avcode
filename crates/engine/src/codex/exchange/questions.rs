//! Delivers durable question outcomes back to app-server.

use avcode_events::QuestionOutcome;
use serde_json::Value;

use crate::question_notice::QuestionProblem;

use super::super::translate::Action;
use super::{Error, Exchange, Message, RequestId, question};

impl Exchange<'_> {
    pub(super) fn ask_question(&mut self, ask: question::Ask) -> Result<(), Error> {
        if self.questions.context(&ask.id).is_some() {
            return Ok(());
        }
        if self.interrupt.is_some() || self.questions.is_full() {
            self.notices
                .log("declined a question with no room to wait for an answer");
            self.turn
                .emit(QuestionProblem::Shape.notice("Codex", ask.offer.question.subagent));
            return self.send_question(&ask.id, ask.offer.context, QuestionOutcome::TurnEnded);
        }
        let key = ask.id.key();
        self.questions.ask(self.turn, ask.id, key, ask.offer);
        Ok(())
    }

    pub(super) fn close_child_requests(&mut self, child: &str) -> Result<(), Error> {
        let declined = self.permissions.close_child(self.turn, child);
        for (id, reply) in self
            .questions
            .remove_matching(self.turn, |reply| reply.thread == child)
        {
            self.send_question(&id, reply, QuestionOutcome::TurnEnded)?;
        }
        self.send_declines(declined)
    }

    pub(super) async fn close_questions(&mut self) -> Result<(), Error> {
        for (id, reply, outcome) in self.questions.end(self.turn).await {
            self.send_question(&id, reply, outcome)?;
        }
        Ok(())
    }

    pub(super) fn send_question(
        &self,
        id: &RequestId,
        reply: question::Reply,
        outcome: QuestionOutcome,
    ) -> Result<(), Error> {
        if let Some(message) = reply.message(id, outcome) {
            self.writes.send(message)?;
        }
        Ok(())
    }

    pub(super) fn late_request(&mut self, message: Message) -> Option<Value> {
        let Message::Request { id, method, params } = message else {
            return None;
        };
        let update = self.translator.decline_outside(&id, &method, &params);
        if let Some(notice) = update.notice {
            self.notices.log(notice);
        }
        for event in update.events {
            self.turn.emit(event);
        }
        if let Some(Action::Discard(message)) = update.action {
            return Some(message);
        }
        None
    }
}
