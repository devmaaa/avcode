//! Routes Claude's control questions between stdio and the thread task.

use avcode_events::QuestionOutcome;

use super::{Error, Exchange, protocol, question};
use crate::question_notice::QuestionProblem;

impl Exchange<'_> {
    pub(super) fn ask_question(
        &mut self,
        ask: question::Ask,
        cancelling: bool,
    ) -> Result<(), Error> {
        let id = ask.request_id;
        match ask.offer {
            Ok(offer) if !cancelling && !self.questions.is_full() => {
                self.questions
                    .ask(self.turn, id.clone(), id, offer.into_offer());
                Ok(())
            }
            offer => {
                let problem = offer.err().unwrap_or(QuestionProblem::Shape);
                if !cancelling || !matches!(problem, QuestionProblem::Shape) {
                    self.notice(format_args!("{}", problem.log()));
                    self.turn.emit(problem.notice("Claude Code", ask.subagent));
                }
                self.writes
                    .send(protocol::deny_permission(&id))
                    .map_err(Error::from)
            }
        }
    }

    pub(in crate::claude) async fn close_questions(&mut self) -> Result<(), Error> {
        for (id, reply, outcome) in self.questions.end(self.turn).await {
            self.reply_to_question(&id, reply, outcome)?;
        }
        Ok(())
    }

    pub(super) fn reply_to_question(
        &self,
        id: &str,
        reply: question::Reply,
        outcome: QuestionOutcome,
    ) -> Result<(), Error> {
        if let Some(message) = reply.message(id, outcome) {
            self.writes.send(message)?;
        }
        Ok(())
    }
}
