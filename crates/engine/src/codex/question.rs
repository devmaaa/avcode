//! App-server user input and MCP elicitation requests.

use std::collections::HashSet;

use avcode_events::{Question, QuestionOption, QuestionOutcome, QuestionRequest, ToolCallId};
use serde_json::{Map, Value, json};

use crate::question_form::{QuestionForm, bounded_text};
use crate::question_notice::{QuestionProblem, looks_secret};
use crate::question_replies::QuestionOffer;
use crate::questions::bounded_request;

use super::protocol::{self, RequestId, identity};

pub(super) const USER_INPUT: &str = "item/tool/requestUserInput";
pub(super) const ELICITATION: &str = "mcpServer/elicitation/request";

pub(super) struct Ask {
    pub(super) id: RequestId,
    pub(super) offer: QuestionOffer<Reply>,
}

pub(super) struct Reply {
    pub(super) thread: String,
    pub(super) form: Option<QuestionForm>,
}

pub(super) fn protected(method: &str, params: &Value) -> Option<QuestionProblem> {
    match method {
        USER_INPUT
            if params["questions"].as_array().is_some_and(|fields| {
                fields.iter().any(|field| {
                    field["isSecret"] == true
                        || ["header", "question"]
                            .iter()
                            .any(|key| field[key].as_str().is_some_and(looks_secret))
                })
            }) =>
        {
            Some(QuestionProblem::Secret)
        }
        ELICITATION if params["mode"] == "url" => {
            Some(QuestionProblem::url(params["url"].as_str()))
        }
        ELICITATION
            if params["isSecret"] == true
                || QuestionForm::is_sensitive(
                    &params["requestedSchema"],
                    params["message"].as_str(),
                ) =>
        {
            Some(QuestionProblem::Secret)
        }
        _ => None,
    }
}

pub(super) fn offer(
    method: &str,
    params: &Value,
    thread: &str,
    tool_call: Option<ToolCallId>,
    subagent: Option<String>,
) -> Result<QuestionOffer<Reply>, QuestionProblem> {
    let (questions, title, form) = if method == USER_INPUT {
        if tool_call.is_none() {
            return Err(QuestionProblem::Shape);
        }
        (
            user_input(params).ok_or(QuestionProblem::Shape)?,
            None,
            None,
        )
    } else {
        if !matches!(
            params["mode"].as_str(),
            Some("form" | "openai/form" | "openaiForm")
        ) {
            return Err(QuestionProblem::Form);
        }
        let (questions, form) =
            QuestionForm::parse(&params["requestedSchema"], params["message"].as_str())?;
        (
            questions,
            bounded_text(&params["message"], 4096),
            Some(form),
        )
    };
    Ok(QuestionOffer {
        question: bounded_request(QuestionRequest {
            tool_call,
            subagent,
            title,
            questions,
        })?,
        context: Reply {
            thread: thread.to_owned(),
            form: form.clone(),
        },
        form,
    })
}

fn user_input(params: &Value) -> Option<Vec<Question>> {
    let fields = params["questions"].as_array()?;
    if fields.is_empty() || fields.len() > 32 {
        return None;
    }
    let mut keys = HashSet::new();
    fields
        .iter()
        .map(|field| {
            let key = identity(field, "id").filter(|key| key.len() <= 256)?;
            if !keys.insert(key)
                || field
                    .get("isSecret")
                    .is_some_and(|flag| flag.as_bool() != Some(false))
            {
                return None;
            }
            let free_text = match field.get("isOther") {
                Some(flag) => flag.as_bool()?,
                None => false,
            };
            let options = options(&field["options"])?;
            let free_text = free_text || options.is_empty();
            Some(Question {
                key: key.into(),
                header: bounded_text(&field["header"], 256),
                text: bounded_text(&field["question"], 4096)?,
                options,
                free_text,
                multi_select: false,
                required: true,
            })
        })
        .collect()
}

fn options(value: &Value) -> Option<Vec<QuestionOption>> {
    if value.is_null() {
        return Some(Vec::new());
    }
    let options = value.as_array()?;
    if options.len() > 64 {
        return None;
    }
    let mut labels = HashSet::new();
    options
        .iter()
        .map(|option| {
            let label = identity(option, "label").filter(|label| label.len() <= 512)?;
            labels.insert(label).then(|| QuestionOption {
                label: label.into(),
                description: bounded_text(&option["description"], 1024),
            })
        })
        .collect()
}

impl Reply {
    pub(super) fn message(self, id: &RequestId, outcome: QuestionOutcome) -> Option<Value> {
        if outcome == QuestionOutcome::Withdrawn {
            return None;
        }
        let result = match (self.form, outcome) {
            (Some(form), QuestionOutcome::Answered { answers }) => {
                form.content(&answers).map_or_else(
                    || negative_form("decline"),
                    |content| json!({ "action": "accept", "content": content }),
                )
            }
            (Some(_), QuestionOutcome::Declined) => negative_form("decline"),
            (Some(_), _) => negative_form("cancel"),
            (None, QuestionOutcome::Answered { answers }) => {
                let answers: Map<String, Value> = answers
                    .into_iter()
                    .map(|answer| {
                        let values: Vec<_> =
                            answer.selected.into_iter().chain(answer.text).collect();
                        (answer.key, json!({ "answers": values }))
                    })
                    .collect();
                json!({ "answers": answers })
            }
            (None, _) => json!({ "answers": {} }),
        };
        Some(protocol::response(id, result))
    }
}

fn negative_form(action: &str) -> Value {
    json!({ "action": action, "content": null })
}

pub(super) fn decline(id: &RequestId, method: &str) -> Value {
    let result = if method == USER_INPUT {
        json!({ "answers": {} })
    } else {
        negative_form("decline")
    };
    protocol::response(id, result)
}
