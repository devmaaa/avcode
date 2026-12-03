//! Claude's AskUserQuestion tool input and stdio control reply.

use std::collections::{HashMap, HashSet};

use avcode_events::{Question, QuestionOption, QuestionOutcome, QuestionRequest, ToolCallId};
use serde_json::{Map, Value, json};

use crate::question_form::bounded_text;
use crate::question_notice::{QuestionProblem, looks_secret};
use crate::question_replies::QuestionOffer;
use crate::questions::bounded_request;

use super::protocol;

#[derive(Debug)]
pub(super) struct Ask {
    pub(super) request_id: String,
    pub(super) offer: Result<Offer, QuestionProblem>,
    pub(super) subagent: Option<String>,
}

#[derive(Debug)]
pub(super) struct Offer {
    question: QuestionRequest,
    context: Reply,
}

#[derive(Debug)]
pub(super) struct Reply {
    input: Value,
    keys: HashMap<String, (String, bool)>,
}

pub(super) fn parse(request: &Value, subagent: Option<String>) -> Result<Offer, QuestionProblem> {
    let input = &request["input"];
    let fields = input["questions"]
        .as_array()
        .ok_or(QuestionProblem::Shape)?;
    if secret(request, &["title"])
        || secret(input, &["title"])
        || fields.iter().any(secret_question)
    {
        return Err(QuestionProblem::Secret);
    }
    if fields.is_empty()
        || fields.len() > 32
        || !known_fields(
            input,
            &[
                "questions",
                "answers",
                "annotations",
                "metadata",
                "title",
                "isSecret",
                "secret",
            ],
        )
        || input.get("metadata").is_some_and(|metadata| {
            !known_fields(metadata, &["source"])
                || metadata
                    .get("source")
                    .is_some_and(|source| source.as_str().is_none_or(|source| source.len() > 256))
        })
    {
        return Err(QuestionProblem::Shape);
    }
    let mut keys = HashMap::new();
    let mut labels = HashSet::new();
    let mut questions = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        let question = parse_question(field, index).ok_or(QuestionProblem::Shape)?;
        let exact = field["question"].as_str().ok_or(QuestionProblem::Shape)?;
        if !labels.insert(exact) {
            return Err(QuestionProblem::Shape);
        }
        keys.insert(
            question.key.clone(),
            (exact.to_owned(), question.multi_select),
        );
        questions.push(question);
    }
    // Prefilled answers and annotations have no place in a new request.
    if input.get("answers").is_some_and(|value| !empty(value))
        || input.get("annotations").is_some_and(|value| !empty(value))
    {
        return Err(QuestionProblem::Shape);
    }
    Ok(Offer {
        question: bounded_request(QuestionRequest {
            tool_call: request["tool_use_id"]
                .as_str()
                .filter(|id| !id.is_empty() && id.len() <= 1024)
                .map(ToolCallId::new),
            title: bounded_text(&request["title"], 256),
            subagent,
            questions,
        })?,
        context: Reply {
            input: input.clone(),
            keys,
        },
    })
}

fn empty(value: &Value) -> bool {
    value.is_null() || value.as_object().is_some_and(Map::is_empty)
}

fn secret(value: &Value, fields: &[&str]) -> bool {
    value["isSecret"] == true
        || value["secret"] == true
        || fields
            .iter()
            .any(|key| value[key].as_str().is_some_and(looks_secret))
}

fn secret_question(field: &Value) -> bool {
    secret(field, &["question", "header"])
        || field["options"].as_array().is_some_and(|options| {
            options
                .iter()
                .any(|option| secret(option, &["label", "description", "preview"]))
        })
}

fn known_fields(value: &Value, fields: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|values| values.keys().all(|key| fields.contains(&key.as_str())))
}

fn parse_question(value: &Value, index: usize) -> Option<Question> {
    if !known_fields(
        value,
        &[
            "question",
            "header",
            "options",
            "multiSelect",
            "isSecret",
            "secret",
        ],
    ) {
        return None;
    }
    let text = value["question"]
        .as_str()
        .filter(|text| !text.trim().is_empty() && text.len() <= 4096)?;
    let options = value["options"].as_array()?;
    if options.is_empty() || options.len() > 64 {
        return None;
    }
    let mut labels = HashSet::new();
    let options = options
        .iter()
        .map(|option| {
            if !known_fields(
                option,
                &["label", "description", "preview", "isSecret", "secret"],
            ) {
                return None;
            }
            let label = option["label"]
                .as_str()
                .filter(|label| !label.trim().is_empty() && label.len() <= 512)?;
            labels.insert(label).then(|| QuestionOption {
                label: label.to_owned(),
                description: bounded_text(&option["description"], 1024),
            })
        })
        .collect::<Option<_>>()?;
    Some(Question {
        key: (index + 1).to_string(),
        header: bounded_text(&value["header"], 256),
        text: text.to_owned(),
        options,
        multi_select: value["multiSelect"].as_bool()?,
        free_text: true,
        required: true,
    })
}

impl Offer {
    pub(super) fn into_offer(self) -> QuestionOffer<Reply> {
        QuestionOffer {
            question: self.question,
            form: None,
            context: self.context,
        }
    }
}

impl Reply {
    pub(super) fn message(mut self, id: &str, outcome: QuestionOutcome) -> Option<Value> {
        match outcome {
            QuestionOutcome::Withdrawn => None,
            QuestionOutcome::Answered { answers } => {
                let answers: Map<String, Value> = answers
                    .into_iter()
                    .filter_map(|answer| {
                        let (text, multi_select) = self.keys.remove(&answer.key)?;
                        let labels = answer.selected.into_iter().chain(answer.text);
                        let value = if multi_select {
                            multi_select_answer(labels)
                        } else {
                            labels.into_iter().next()?
                        };
                        Some((text, Value::String(value)))
                    })
                    .collect();
                self.input["answers"] = Value::Object(answers);
                Some(protocol::control_success(
                    id,
                    &json!({
                        "behavior": "allow", "updatedInput": self.input
                    }),
                ))
            }
            _ => Some(protocol::deny_permission(id)),
        }
    }
}

// The Agent SDK's AskUserQuestion answers use strings. Quote terms containing
// the separator or quotes before joining the labels and any custom text.
fn multi_select_answer(labels: impl Iterator<Item = String>) -> String {
    labels
        .map(|label| {
            if label.contains(", ") || label.contains('"') {
                Value::String(label).to_string()
            } else {
                label
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}
