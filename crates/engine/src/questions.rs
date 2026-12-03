//! The thread task's pending questions and their durable resolution.

use std::collections::HashSet;

use avcode_events::{
    Question, QuestionAnswer, QuestionId, QuestionOutcome, QuestionRequest, QuestionResponse,
    RejectionKind, ThreadEvent,
};

use crate::driver::AskedQuestion;
use crate::question_notice::QuestionProblem;
use crate::thread_log::{LogError, recording::ThreadLogRecorder};

#[derive(Default)]
pub(crate) struct PendingQuestions {
    waiting: Vec<(QuestionId, AskedQuestion)>,
    ended: bool,
}

impl PendingQuestions {
    pub(crate) fn is_waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    pub(crate) async fn ask(
        &mut self,
        log: &mut ThreadLogRecorder,
        request: AskedQuestion,
        turn_ended: bool,
    ) -> Result<(), LogError> {
        self.ask_scoped(log, request, turn_ended, "q").await
    }

    pub(crate) async fn ask_async(
        &mut self,
        log: &mut ThreadLogRecorder,
        request: AskedQuestion,
        turn_ended: bool,
    ) -> Result<(), LogError> {
        self.ask_scoped(log, request, turn_ended, "async-q").await
    }

    async fn ask_scoped(
        &mut self,
        log: &mut ThreadLogRecorder,
        request: AskedQuestion,
        turn_ended: bool,
        prefix: &str,
    ) -> Result<(), LogError> {
        let id = QuestionId(format!("{prefix}{}", log.next_seq()));
        let event = ThreadEvent::QuestionRequested {
            id: id.clone(),
            question: request.question.clone(),
        };
        if self.ended || turn_ended {
            let outcome = QuestionOutcome::TurnEnded;
            log.record_batch(vec![event, resolution(id, outcome.clone())])
                .await?;
            let _ = request.reply.send(outcome);
        } else {
            log.record(event).await?;
            self.waiting.push((id, request));
        }
        Ok(())
    }

    pub(crate) async fn answer(
        &mut self,
        log: &mut ThreadLogRecorder,
        id: &QuestionId,
        answer: QuestionAnswer,
    ) -> Result<(), LogError> {
        let Some(index) = self.waiting.iter().position(|(waiting, _)| waiting == id) else {
            log.reject(RejectionKind::QuestionNotWaiting, NO_QUESTION)
                .await;
            return Ok(());
        };
        let request = &self.waiting[index].1;
        let outcome = match answer {
            QuestionAnswer::Declined => QuestionOutcome::Declined,
            QuestionAnswer::Answered { answers }
                if (!id.is_asynchronous() || !answers.is_empty())
                    && valid_answers(&request.question.questions, &answers)
                    && request
                        .form
                        .as_ref()
                        .is_none_or(|form| form.content(&answers).is_some()) =>
            {
                QuestionOutcome::Answered { answers }
            }
            _ => {
                log.reject(
                    RejectionKind::InvalidQuestionAnswer,
                    "the answer does not match the questions and choices offered",
                )
                .await;
                return Ok(());
            }
        };
        let (id, pending) = self.waiting.remove(index);
        log.record(resolution(id.clone(), outcome.clone())).await?;
        if pending.reply.send(outcome).is_err() {
            log.record(ThreadEvent::EngineNotice {
                text: format!(
                    "Question answer {} was saved but could not reach the harness.",
                    id.0
                ),
            })
            .await?;
        }
        Ok(())
    }

    pub(crate) async fn withdraw(
        &mut self,
        log: &mut ThreadLogRecorder,
        key: &str,
    ) -> Result<(), LogError> {
        if let Some(index) = self
            .waiting
            .iter()
            .position(|(_, request)| request.key == key)
        {
            let (id, pending) = self.waiting.remove(index);
            log.record(resolution(id, QuestionOutcome::Withdrawn))
                .await?;
            let _ = pending.reply.send(QuestionOutcome::Withdrawn);
        }
        Ok(())
    }

    pub(crate) async fn end(&mut self, log: &mut ThreadLogRecorder) -> Result<(), LogError> {
        self.ended = true;
        let waiting = std::mem::take(&mut self.waiting);
        let events: Vec<_> = waiting
            .iter()
            .map(|(id, _)| resolution(id.clone(), QuestionOutcome::TurnEnded))
            .collect();
        if !events.is_empty() {
            log.record_batch(events).await?;
        }
        for (_, request) in waiting {
            let _ = request.reply.send(QuestionOutcome::TurnEnded);
        }
        Ok(())
    }
}

pub(crate) const NO_QUESTION: &str = "no such question is waiting";
const MAX_QUESTION_BYTES: usize = 128 * 1024;

pub(crate) fn bounded_request(
    request: QuestionRequest,
) -> Result<QuestionRequest, QuestionProblem> {
    if request.questions.is_empty()
        || serde_json::to_vec(&request).map_or(true, |json| json.len() > MAX_QUESTION_BYTES)
    {
        return Err(QuestionProblem::Shape);
    }
    Ok(request)
}

fn resolution(id: QuestionId, outcome: QuestionOutcome) -> ThreadEvent {
    ThreadEvent::QuestionResolved { id, outcome }
}

fn valid_answers(questions: &[Question], answers: &[QuestionResponse]) -> bool {
    let mut seen = HashSet::new();
    answers.iter().all(|answer| {
        seen.insert(answer.key.as_str())
            && questions
                .iter()
                .find(|question| question.key == answer.key)
                .is_some_and(|question| valid_answer(question, answer))
    }) && questions
        .iter()
        .filter(|question| question.required)
        .all(|question| seen.contains(question.key.as_str()))
        && serde_json::to_vec(answers).is_ok_and(|json| json.len() <= MAX_QUESTION_BYTES)
}

fn valid_answer(question: &Question, answer: &QuestionResponse) -> bool {
    let count = answer.selected.len() + usize::from(answer.text.is_some());
    let mut labels = HashSet::new();
    count > 0
        && (question.multi_select || count == 1)
        && answer
            .text
            .as_ref()
            .is_none_or(|text| question.free_text && text.len() <= 16 * 1024)
        && answer.selected.iter().all(|label| {
            labels.insert(label) && question.options.iter().any(|option| option.label == *label)
        })
}
