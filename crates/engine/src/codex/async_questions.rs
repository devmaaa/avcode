//! Codex questions that stay open on their owning harness session.

use std::future::poll_fn;
use std::pin::Pin;
use std::task::Poll;

use avcode_events::{
    EngineMessageSource, Question, QuestionOption, QuestionOutcome, QuestionRequest, ThreadEvent,
    ToolCallId,
};
use serde_json::{Value, json};
use tokio::sync::oneshot;

use crate::driver::{Prompt, Turn};
use crate::question_notice::{QuestionProblem, looks_secret};
use crate::questions::bounded_request;

const MAX_PENDING: usize = 16;
const MAX_QUESTIONS: usize = 8;
const MAX_OPTIONS: usize = 16;

pub(super) struct Offer {
    pub(super) item: String,
    pub(super) request: QuestionRequest,
}

#[derive(Default)]
pub(super) struct Pending(Vec<(Offer, oneshot::Receiver<QuestionOutcome>)>);

pub(super) struct Reply {
    pub(super) text: String,
    pub(super) dismissed: bool,
}

impl Offer {
    pub(super) fn from_item(
        item: &Value,
        id: &str,
        tool: ToolCallId,
    ) -> Result<Self, QuestionProblem> {
        let questions = item["questions"].as_array().ok_or(QuestionProblem::Shape)?;
        if questions.len() > MAX_QUESTIONS || reply_key(id, MAX_QUESTIONS).len() > 512 {
            return Err(QuestionProblem::Shape);
        }
        let questions = questions
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let title = item["title"]
                    .as_str()
                    .filter(|text| !text.trim().is_empty() && text.chars().count() <= 512)
                    .ok_or(QuestionProblem::Shape)?;
                if item["isSecret"] == true || looks_secret(title) {
                    return Err(QuestionProblem::Secret);
                }
                Ok(Question {
                    key: index.to_string(),
                    text: title.into(),
                    options: options(&item["options"])?,
                    free_text: true,
                    ..Question::default()
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let request = bounded_request(QuestionRequest {
            tool_call: Some(tool),
            questions,
            ..QuestionRequest::default()
        })?;
        Ok(Self {
            item: id.into(),
            request,
        })
    }

    fn reply(self, outcome: &QuestionOutcome) -> Option<Reply> {
        let dismissed = *outcome == QuestionOutcome::Declined;
        let mut body = Vec::new();
        for (index, question) in self.request.questions.into_iter().enumerate() {
            let answer = match outcome {
                QuestionOutcome::Declined => "The user declined to answer this question.".into(),
                QuestionOutcome::Answered { answers } => {
                    let Some(answer) = answers.iter().find(|answer| answer.key == question.key)
                    else {
                        continue;
                    };
                    answer
                        .selected
                        .iter()
                        .map(String::as_str)
                        .chain(answer.text.as_deref())
                        .collect::<Vec<_>>()
                        .join("\n")
                }
                _ => return None,
            };
            body.push(json!({
                "answer": answer,
                "question": question.text.replace(['\r', '\n'], " "),
                "questionItemId": reply_key(&self.item, index)
            }));
        }
        if body.is_empty() {
            return None;
        }
        Some(Reply {
            text: format!(
                "<send_user_message_question_reply>\n{}\n</send_user_message_question_reply>",
                json!(body)
            ),
            dismissed,
        })
    }
}

impl Pending {
    pub(super) fn open(&mut self, turn: &Turn, offer: Offer) {
        if self.0.iter().any(|(prior, _)| prior.item == offer.item) {
            return;
        }
        if self.0.len() >= MAX_PENDING {
            turn.emit(QuestionProblem::Shape.notice("Codex", None));
            return;
        }
        let receiver =
            turn.ask_async_question(format!("codex:async:{}", offer.item), offer.request.clone());
        self.0.push((offer, receiver));
    }

    pub(super) async fn next(&mut self) -> Reply {
        poll_fn(|cx| {
            while let Some((index, outcome)) =
                self.0.iter_mut().enumerate().find_map(|(index, (_, rx))| {
                    match Future::poll(Pin::new(rx), cx) {
                        Poll::Ready(result) => Some((index, result.ok())),
                        Poll::Pending => None,
                    }
                })
            {
                let (offer, _) = self.0.remove(index);
                if let Some(reply) = outcome.and_then(|outcome| offer.reply(&outcome)) {
                    return Poll::Ready(reply);
                }
            }
            Poll::Pending
        })
        .await
    }

    pub(super) fn close(&mut self) -> Vec<ThreadEvent> {
        self.0
            .drain(..)
            .filter_map(|(_, mut rx)| match rx.try_recv().ok()? {
                QuestionOutcome::Answered { .. } => Some(not_sent(false)),
                QuestionOutcome::Declined => Some(not_sent(true)),
                _ => None,
            })
            .collect()
    }
}

impl Reply {
    pub(super) fn prompt(self) -> Prompt {
        Prompt {
            text: self.text,
            origin: Some(EngineMessageSource::AsyncQuestionAnswer),
        }
    }
}

pub(super) fn not_sent(dismissed: bool) -> ThreadEvent {
    let text = if dismissed {
        "The saved question dismissal was not sent to Codex."
    } else {
        "The saved question answer was not sent to Codex."
    };
    ThreadEvent::EngineNotice { text: text.into() }
}

pub(super) fn unconfirmed(dismissed: bool) -> ThreadEvent {
    let text = if dismissed {
        "Codex did not confirm receipt of the saved question dismissal."
    } else {
        "Codex did not confirm receipt of the saved question answer."
    };
    ThreadEvent::EngineNotice { text: text.into() }
}

fn options(value: &Value) -> Result<Vec<QuestionOption>, QuestionProblem> {
    if value.is_null() {
        return Ok(Vec::new());
    }
    let options = value
        .as_array()
        .filter(|options| options.len() <= MAX_OPTIONS)
        .ok_or(QuestionProblem::Shape)?;
    options
        .iter()
        .map(|option| {
            let label = option
                .as_str()
                .filter(|text| {
                    !text.trim().is_empty()
                        && text.chars().count() <= 512
                        && !text.chars().any(char::is_control)
                })
                .ok_or(QuestionProblem::Shape)?;
            Ok(QuestionOption {
                label: label.into(),
                description: None,
            })
        })
        .collect()
}

fn reply_key(item: &str, index: usize) -> String {
    json!(["request_user_input_async", item, index]).to_string()
}

#[cfg(test)]
#[test]
fn closing_unwritten_answers_explains_they_were_not_sent() {
    let mut pending = Pending::default();
    for outcome in [
        QuestionOutcome::Answered { answers: vec![] },
        QuestionOutcome::Declined,
    ] {
        let (send, receive) = oneshot::channel();
        pending.0.push((
            Offer {
                item: "question".into(),
                request: QuestionRequest::default(),
            },
            receive,
        ));
        send.send(outcome).unwrap();
    }
    assert_eq!(
        pending.close(),
        [
            ThreadEvent::EngineNotice {
                text: "The saved question answer was not sent to Codex.".into()
            },
            ThreadEvent::EngineNotice {
                text: "The saved question dismissal was not sent to Codex.".into()
            },
        ]
    );
}
