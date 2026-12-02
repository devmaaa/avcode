//! ACP v1 session-scoped elicitation requests and replies.

use avcode_events::{
    PermissionOptionId, PermissionOutcome, Question, QuestionOption, QuestionOutcome,
    QuestionRequest, ToolCallId,
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

use crate::question_form::{QuestionForm, bounded_text};
use crate::question_notice::{QuestionProblem, looks_secret};
use crate::question_replies::QuestionOffer;
use crate::questions::bounded_request;

use super::protocol::Id;

#[derive(Debug)]
pub(super) struct Reply {
    pub(super) session: String,
    kind: ReplyKind,
}

#[derive(Debug)]
enum ReplyKind {
    Form(QuestionForm),
    Choice(HashMap<String, PermissionOptionId>),
}

pub(super) fn protected(params: &Value) -> Option<QuestionProblem> {
    if params["mode"] == "url" {
        return Some(QuestionProblem::url(params["url"].as_str()));
    }
    let schema = &params["requestedSchema"];
    (params["isSecret"] == true || QuestionForm::is_sensitive(schema, params["message"].as_str()))
        .then_some(QuestionProblem::Secret)
}

pub(super) fn offer(
    params: &Value,
    session: &str,
    subagent: Option<String>,
) -> Result<QuestionOffer<Reply>, QuestionProblem> {
    if params["mode"] != "form" {
        return Err(QuestionProblem::Form);
    }
    let (questions, form) =
        QuestionForm::parse(&params["requestedSchema"], params["message"].as_str())?;
    Ok(QuestionOffer {
        question: bounded_request(QuestionRequest {
            tool_call: params["toolCallId"]
                .as_str()
                .filter(|id| !id.is_empty() && id.len() <= 1024)
                .map(ToolCallId::new),
            subagent,
            title: bounded_text(&params["message"], 4096),
            questions,
        })?,
        context: Reply {
            session: session.to_owned(),
            kind: ReplyKind::Form(form.clone()),
        },
        form: Some(form),
    })
}

pub(super) fn is_native_choice(params: &Value) -> bool {
    params["toolCall"]["toolCallId"]
        .as_str()
        .is_some_and(|id| id.starts_with("interaction_"))
}

pub(super) fn native_choice(
    params: &Value,
    session: &str,
    subagent: Option<String>,
) -> Result<QuestionOffer<Reply>, QuestionProblem> {
    let tool = &params["toolCall"];
    let text = bounded_text(&tool["title"], 4096).ok_or(QuestionProblem::Shape)?;
    if params["isSecret"] == true
        || tool["isSecret"] == true
        || tool["title"].as_str().is_some_and(looks_secret)
    {
        return Err(QuestionProblem::Secret);
    }
    if !tool["rawInput"].is_null()
        && !tool["rawInput"]
            .as_object()
            .is_some_and(serde_json::Map::is_empty)
        || !tool["rawOutput"].is_null()
        || !tool["content"].is_null()
        || !tool["locations"].is_null()
    {
        return Err(QuestionProblem::Shape);
    }
    if !matches!(tool["status"].as_str(), None | Some("pending"))
        || !matches!(tool["kind"].as_str(), None | Some("other"))
    {
        return Err(QuestionProblem::Shape);
    }
    let offered = params["options"]
        .as_array()
        .filter(|choices| (1..=32).contains(&choices.len()))
        .ok_or(QuestionProblem::Shape)?;
    let (options, mapping) = native_options(offered)?;
    let call = tool["toolCallId"]
        .as_str()
        .filter(|id| id.len() <= 1024)
        .ok_or(QuestionProblem::Shape)?;
    Ok(QuestionOffer {
        question: bounded_request(QuestionRequest {
            tool_call: Some(ToolCallId::new(call)),
            subagent,
            title: None,
            questions: vec![Question {
                key: "choice".into(),
                text,
                options,
                required: true,
                ..Question::default()
            }],
        })?,
        form: None,
        context: Reply {
            session: session.into(),
            kind: ReplyKind::Choice(mapping),
        },
    })
}

fn native_options(
    choices: &[Value],
) -> Result<(Vec<QuestionOption>, HashMap<String, PermissionOptionId>), QuestionProblem> {
    let mut ids = HashSet::new();
    let mut labels = HashMap::new();
    let mut options = Vec::new();
    for choice in choices {
        let id = choice["optionId"]
            .as_str()
            .filter(|id| !id.trim().is_empty() && id.len() <= 1024)
            .ok_or(QuestionProblem::Shape)?;
        let name = choice["name"]
            .as_str()
            .filter(|name| !name.trim().is_empty() && name.len() <= 512)
            .ok_or(QuestionProblem::Shape)?;
        if looks_secret(name) || choice["isSecret"] == true {
            return Err(QuestionProblem::Secret);
        }
        if choice["kind"] != "allow_once" || !ids.insert(id) || labels.contains_key(name) {
            return Err(QuestionProblem::Shape);
        }
        labels.insert(name.into(), PermissionOptionId::new(id));
        options.push(QuestionOption {
            label: name.into(),
            description: None,
        });
    }
    Ok((options, labels))
}

impl Reply {
    pub(super) fn message(self, id: &Id, outcome: QuestionOutcome) -> Value {
        let form = match self.kind {
            ReplyKind::Form(form) => form,
            ReplyKind::Choice(choices) => return native_reply(id, &choices, outcome),
        };
        match outcome {
            QuestionOutcome::Answered { answers } => form.content(&answers).map_or_else(
                || negative(id, "decline"),
                |content| response(id, &json!({ "action": "accept", "content": content })),
            ),
            QuestionOutcome::Declined => negative(id, "decline"),
            _ => negative(id, "cancel"),
        }
    }
}

fn native_reply(
    id: &Id,
    choices: &HashMap<String, PermissionOptionId>,
    outcome: QuestionOutcome,
) -> Value {
    if let QuestionOutcome::Answered { answers } = outcome
        && let [answer] = answers.as_slice()
        && let [label] = answer.selected.as_slice()
        && let Some(option) = choices.get(label)
    {
        return super::protocol::permission_answer(
            id,
            &PermissionOutcome::Selected {
                option: option.clone(),
            },
        );
    }
    super::permission::cancelled(id)
}

pub(super) fn negative(id: &Id, action: &str) -> Value {
    response(id, &json!({ "action": action }))
}

fn response(id: &Id, result: &Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id.value(), "result": result})
}
