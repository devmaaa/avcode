//! Routing and teardown for ACP elicitations during a prompt.

use avcode_events::QuestionOutcome;
use serde_json::Value;

use super::{Connection, Error, Exchange, Id, Inbox, questions, session_id};
use crate::question_notice::QuestionProblem;

impl Exchange<'_> {
    pub(super) async fn elicitation(
        &mut self,
        connection: &Connection,
        inbox: &mut Inbox,
        id: Id,
        params: &Value,
    ) -> Result<(), Error> {
        let scope = session_id(params)
            .filter(|_| params["requestId"].is_null())
            .filter(|id| *id == self.session || self.subagents.contains(id));
        let subagent = scope
            .filter(|scope| *scope != self.session)
            .map(str::to_owned);
        let offer = match (questions::protected(params), scope) {
            (Some(problem), _) => Err(problem),
            (None, Some(scope)) if self.cancel_at.is_none() && !self.questions.is_full() => {
                questions::offer(params, scope, subagent.clone())
            }
            _ => Err(QuestionProblem::OutsideTurn),
        };
        match offer {
            Ok(offer) => {
                let key = id.key();
                self.questions.ask(self.turn, id, key, offer);
                Ok(())
            }
            Err(problem) => {
                inbox.notice(problem.log());
                self.turn.emit(problem.notice("Antigravity", subagent));
                connection.send(questions::negative(&id, "decline")).await
            }
        }
    }

    pub(super) async fn native_choice(
        &mut self,
        connection: &Connection,
        inbox: &mut Inbox,
        id: Id,
        params: &Value,
    ) -> Result<(), Error> {
        let scope = session_id(params)
            .filter(|session| *session == self.session || self.subagents.contains(session));
        let subagent = scope
            .filter(|scope| *scope != self.session)
            .map(str::to_owned);
        let offer = match scope {
            Some(scope) if self.cancel_at.is_none() && !self.questions.is_full() => {
                questions::native_choice(params, scope, subagent.clone())
            }
            _ => Err(QuestionProblem::OutsideTurn),
        };
        match offer {
            Ok(offer) => {
                let key = id.key();
                self.questions.ask(self.turn, id, key, offer);
                Ok(())
            }
            Err(problem) => {
                inbox.notice(problem.log());
                self.turn.emit(problem.notice("Antigravity", subagent));
                connection
                    .send(super::super::permission::cancelled(&id))
                    .await
            }
        }
    }

    pub(in crate::acp) async fn close_questions(
        &mut self,
        connection: &Connection,
    ) -> Result<(), Error> {
        for (id, reply, outcome) in self.questions.end(self.turn).await {
            Self::send_question(connection, &id, reply, outcome).await?;
        }
        Ok(())
    }

    pub(super) async fn send_question(
        connection: &Connection,
        id: &Id,
        reply: questions::Reply,
        outcome: QuestionOutcome,
    ) -> Result<(), Error> {
        connection.send(reply.message(id, outcome)).await
    }
}
