//! ACP v1 session-scoped elicitation requests and replies.

use avcode_events::{QuestionOutcome, QuestionRequest, ToolCallId};
use serde_json::{Value, json};

use crate::question_form::{QuestionForm, bounded_text};
use crate::question_notice::QuestionProblem;
use crate::question_replies::QuestionOffer;
use crate::questions::bounded_request;

use super::protocol::Id;

pub(super) struct Reply {
    pub(super) session: String,
    form: QuestionForm,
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
            form: form.clone(),
        },
        form: Some(form),
    })
}

impl Reply {
    pub(super) fn message(self, id: &Id, outcome: QuestionOutcome) -> Value {
        match outcome {
            QuestionOutcome::Answered { answers } => self.form.content(&answers).map_or_else(
                || negative(id, "decline"),
                |content| response(id, &json!({ "action": "accept", "content": content })),
            ),
            QuestionOutcome::Declined => negative(id, "decline"),
            _ => negative(id, "cancel"),
        }
    }
}

pub(super) fn negative(id: &Id, action: &str) -> Value {
    response(id, &json!({ "action": action }))
}

fn response(id: &Id, result: &Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id.value(), "result": result})
}
