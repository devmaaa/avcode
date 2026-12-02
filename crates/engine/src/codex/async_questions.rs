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

use crate::driver::{IdleOutput, Prompt, Turn};
use crate::question_notice::{QuestionProblem, looks_secret};
use crate::questions::bounded_request;

use super::protocol::{Message, identity};
use super::translate::tool_id;

const MAX_PENDING: usize = 16;
const MAX_QUESTIONS: usize = 8;
const MAX_OPTIONS: usize = 16;

pub(super) enum Update {
    Offer { offer: Offer, repeated: bool },
    Withdraw(String),
}

pub(super) struct Offer {
    pub(super) item: String,
    pub(super) request: QuestionRequest,
}

#[derive(Default)]
pub(super) struct Pending(Vec<(Offer, oneshot::Receiver<QuestionOutcome>)>);

pub(super) enum RetiredOffer {
    Withdraw(String),
    AnswerSaved { dismissed: bool },
}

impl RetiredOffer {
    pub(super) fn publish(self, turn: &Turn) {
        match self {
            Self::Withdraw(key) => turn.withdraw_question(key),
            Self::AnswerSaved { dismissed } => turn.emit(not_sent(dismissed)),
        }
    }

    pub(super) fn into_idle(self) -> IdleOutput {
        match self {
            Self::Withdraw(key) => IdleOutput::WithdrawDecision(key),
            Self::AnswerSaved { dismissed } => IdleOutput::Events(vec![not_sent(dismissed)]),
        }
    }
}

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
        if crate::permission_contract::conflict(item) {
            return Err(QuestionProblem::Shape);
        }
        let questions = item["questions"].as_array().ok_or(QuestionProblem::Shape)?;
        if questions.is_empty()
            || questions.len() > MAX_QUESTIONS
            || reply_key(id, MAX_QUESTIONS).len() > 512
        {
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
    pub(super) fn update(&mut self, turn: &Turn, update: Update) {
        match update {
            Update::Offer { offer, repeated } => self.open(turn, offer, repeated),
            Update::Withdraw(item) => self.withdraw(turn, &item),
        }
    }

    fn open(&mut self, turn: &Turn, offer: Offer, repeated: bool) {
        let prior = self.0.iter().find(|(prior, _)| prior.item == offer.item);
        if prior.map_or(repeated, |(prior, _)| prior.request == offer.request) {
            return;
        }
        self.withdraw(turn, &offer.item);
        if self.0.len() >= MAX_PENDING {
            turn.emit(QuestionProblem::Shape.notice("Codex", None));
            return;
        }
        let receiver = turn.ask_async_question(key(&offer.item), offer.request.clone());
        self.0.push((offer, receiver));
    }

    fn withdraw(&mut self, turn: &Turn, item: &str) {
        if let Some(index) = self.0.iter().position(|(prior, _)| prior.item == item) {
            self.retire(index).publish(turn);
        }
    }

    pub(super) fn changed_late(
        &mut self,
        message: &Message,
        active_turn: Option<&str>,
    ) -> Option<RetiredOffer> {
        let Message::Notification { method, params } = message else {
            return None;
        };
        let item = &params["item"];
        if method != "item/completed" || item["type"] != "agentMessage" {
            return None;
        }
        let thread = identity(params, "threadId")?;
        let turn = identity(params, "turnId")?;
        let id = identity(item, "id")?;
        let asynchronous = item["delivery"] == "async";
        if active_turn == Some(turn) && asynchronous {
            return None;
        }
        let tool = tool_id(thread, turn, id);
        let index = self.0.iter().position(|(offer, _)| {
            offer.item == id && offer.request.tool_call.as_ref() == Some(&tool)
        })?;
        let (offer, _) = &self.0[index];
        if asynchronous
            && Offer::from_item(item, id, tool).is_ok_and(|new| new.request == offer.request)
        {
            return None;
        }
        Some(self.retire(index))
    }

    fn retire(&mut self, index: usize) -> RetiredOffer {
        let (offer, mut receiver) = self.0.remove(index);
        match receiver.try_recv() {
            Ok(QuestionOutcome::Answered { .. }) => RetiredOffer::AnswerSaved { dismissed: false },
            Ok(QuestionOutcome::Declined) => RetiredOffer::AnswerSaved { dismissed: true },
            _ => RetiredOffer::Withdraw(key(&offer.item)),
        }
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

fn key(item: &str) -> String {
    format!("codex:async:{item}")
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

#[tokio::test]
async fn a_changed_offer_withdraws_the_old_choices_before_opening_new_ones() {
    use crate::driver::TurnOutput;
    use tokio::sync::{mpsc, watch};

    let offer = |label: &str| {
        Offer::from_item(
            &json!({"questions":[{"title":"Choose","options":[label]}]}),
            "same-item",
            ToolCallId::new("same-tool"),
        )
        .unwrap()
    };
    let (output, mut events) = mpsc::unbounded_channel();
    let (_cancel, cancelled) = watch::channel(false);
    let (_mode, mode) = watch::channel(avcode_events::PermissionMode::Ask);
    let turn = Turn::new(output, cancelled, mode);
    let mut pending = Pending::default();

    pending.open(&turn, offer("old"), false);
    let TurnOutput::AsyncQuestion(first) = events.try_recv().unwrap() else {
        panic!("expected first offer")
    };
    pending.open(&turn, offer("old"), true);
    assert!(events.try_recv().is_err());
    pending.open(&turn, offer("new"), true);
    assert!(
        matches!(events.try_recv().unwrap(), TurnOutput::QuestionWithdrawn(key) if key == first.key)
    );
    let TurnOutput::AsyncQuestion(second) = events.try_recv().unwrap() else {
        panic!("expected new offer")
    };
    assert_eq!(second.question.questions[0].options[0].label, "new");
    assert!(first.reply.send(QuestionOutcome::Declined).is_err());
}

#[test]
fn changed_late_completions_withdraw_only_the_matching_scope() {
    let item = |choice: &str| {
        json!({
            "id":"item","type":"agentMessage","delivery":"async",
            "questions":[{"title":"Choose","options":[choice]}]
        })
    };
    let repeat = |owner: &str, choice: &str| Message::Notification {
        method: "item/completed".into(),
        params: json!({"threadId": owner, "turnId": "turn", "item": item(choice)}),
    };
    let (send, receiver) = oneshot::channel();
    let offer = Offer::from_item(&item("old"), "item", tool_id("thread", "turn", "item")).unwrap();
    let mut pending = Pending(vec![(offer, receiver)]);
    assert!(
        pending
            .changed_late(&repeat("other", "new"), None)
            .is_none()
    );
    assert!(
        pending
            .changed_late(&repeat("thread", "old"), None)
            .is_none()
    );
    assert!(
        matches!(pending.changed_late(&repeat("thread", "new"), None),
        Some(RetiredOffer::Withdraw(key)) if key == "codex:async:item")
    );
    assert!(send.send(QuestionOutcome::Declined).is_err());
}
