//! Associates questions with the Codex turn or native subagent that owns them.

use serde_json::Value;

use super::super::{protocol::RequestId, question};
use super::{Action, Translation, Translator, identity, tool_id};
use crate::question_notice::QuestionProblem;

impl Translator {
    pub(super) fn question(&self, id: RequestId, method: &str, params: &Value) -> Translation {
        let item = identity(params, "itemId");
        let Some((thread, turn)) = self
            .permission_turn(method, params)
            .filter(|_| method != question::USER_INPUT || item.is_some())
        else {
            return self.decline_outside(&id, method, params);
        };
        let offer = match question::protected(method, params) {
            Some(problem) => Err(problem),
            None => {
                let turn = turn.unwrap_or(&self.root.turn);
                let tool = item.map(|item| tool_id(thread, turn, item));
                let subagent = (thread != self.root.thread).then(|| thread.to_owned());
                question::offer(method, params, thread, tool, subagent)
            }
        };
        match offer {
            Ok(offer) => Translation::action(Action::Question(question::Ask { id, offer })),
            Err(problem) => self.rejected_question(&id, method, params, problem),
        }
    }

    pub(super) fn decline_question(
        &self,
        id: &RequestId,
        method: &str,
        params: &Value,
    ) -> Translation {
        self.rejected_question(
            id,
            method,
            params,
            question::protected(method, params).unwrap_or(QuestionProblem::OutsideTurn),
        )
    }

    fn rejected_question(
        &self,
        id: &RequestId,
        method: &str,
        params: &Value,
        problem: QuestionProblem,
    ) -> Translation {
        let subagent = self
            .permission_turn(method, params)
            .map(|(thread, _)| thread)
            .filter(|thread| *thread != self.root.thread)
            .map(str::to_owned);
        let log = problem.log();
        let mut translation = Translation::with(problem.notice("Codex", subagent));
        translation.action = Some(Action::Discard(question::decline(id, method)));
        translation.notice = Some(log);
        translation
    }
}
