//! Selects and writes the person's next answer while a Codex turn is running.

use avcode_events::{PermissionOutcome, QuestionOutcome};

use crate::question_replies::QuestionReplies;

use super::super::async_questions;
use super::{Error, Exchange, Permissions, RequestId, question};

pub(super) enum Answer {
    Permission(RequestId, PermissionOutcome),
    Question(RequestId, question::Reply, QuestionOutcome),
    AsyncQuestion(async_questions::Reply),
}

pub(super) async fn next(
    permissions: &mut Permissions,
    questions: &mut QuestionReplies<RequestId, question::Reply>,
    asynchronous: &mut async_questions::Pending,
    can_steer: bool,
) -> Answer {
    tokio::select! {
        biased;
        reply = asynchronous.next(), if can_steer => Answer::AsyncQuestion(reply),
        Some((id, outcome)) = permissions.next_answer() => Answer::Permission(id, outcome),
        (id, reply, outcome) = questions.next() => Answer::Question(id, reply, outcome),
    }
}

impl Exchange<'_> {
    pub(super) async fn send_answer(&mut self, answer: Answer) -> Result<(), Error> {
        match answer {
            Answer::Permission(id, outcome) => self.answer(&id, &outcome).await,
            Answer::Question(id, reply, outcome) => self.send_question(&id, reply, outcome).await,
            Answer::AsyncQuestion(reply) => self.steer_async_answer(reply).await,
        }
    }
}
