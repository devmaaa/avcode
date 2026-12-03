//! App-server permission request kinds and once-only decisions.

use avcode_events::{
    PermissionOption, PermissionOptionId, PermissionOptionKind, PermissionOutcome, ThreadEvent,
    ToolCall, ToolCallId, ToolKind, ToolStatus,
};
use serde_json::{Value, json};

use crate::driver::PermissionDetails;
use crate::question_notice::QuestionProblem;

use super::protocol::{self, RequestId, identity};
use super::question::{ELICITATION, USER_INPUT};

pub(super) mod contract;
pub(super) mod mcp;

const COMMAND: &str = "item/commandExecution/requestApproval";
const FILE_CHANGE: &str = "item/fileChange/requestApproval";
const PERMISSIONS: &str = "item/permissions/requestApproval";

pub(super) enum Kind {
    Command(CommandChoices),
    FileChange,
    AdditionalPermissions(Result<Value, avcode_events::PermissionIssue>),
    McpElicitation,
    McpQuestion(String),
}

pub(super) struct CommandChoices {
    accept: bool,
    cancel: bool,
}

impl CommandChoices {
    fn from_request(params: &Value) -> Self {
        let decisions = &params["availableDecisions"];
        let offered = |decision: &str| {
            decisions.is_null()
                || decisions
                    .as_array()
                    .is_some_and(|choices| choices.iter().any(|choice| choice == decision))
        };
        Self {
            accept: offered("accept"),
            cancel: offered("cancel"),
        }
    }

    fn negative(&self, stop: bool) -> &'static str {
        if self.cancel && stop {
            "cancel"
        } else {
            "decline"
        }
    }
}

pub(super) struct Approval {
    pub(super) id: RequestId,
    pub(super) thread: String,
    pub(super) tool: ToolCallId,
    pub(super) details: PermissionDetails,
    pub(super) kind: Kind,
    pub(super) waiting_mcp: Option<Box<mcp::Waiting>>,
}

impl Kind {
    pub(super) fn for_request(method: &str, params: &Value) -> Option<Self> {
        match method {
            COMMAND => Some(Self::Command(CommandChoices::from_request(params))),
            FILE_CHANGE => Some(Self::FileChange),
            PERMISSIONS => Some(Self::AdditionalPermissions(contract::additional(params))),
            ELICITATION
                if params["mode"] == "form"
                    && params["_meta"]["codex_approval_kind"] == "mcp_tool_call"
                    && params["requestedSchema"]["properties"]
                        .as_object()
                        .is_some_and(serde_json::Map::is_empty) =>
            {
                Some(Self::McpElicitation)
            }
            USER_INPUT => mcp_question(params).map(|id| Self::McpQuestion(id.into())),
            _ => None,
        }
    }

    pub(super) fn is_mcp(&self) -> bool {
        matches!(self, Self::McpElicitation | Self::McpQuestion(_))
    }

    pub(super) fn answer(&self, id: &RequestId, outcome: &PermissionOutcome) -> Value {
        if let Self::Command(choices) = self {
            let decision = match outcome {
                PermissionOutcome::Selected { option }
                    if matches!(option.0.as_str(), "accept" | "acceptForThread")
                        && choices.accept =>
                {
                    "accept"
                }
                PermissionOutcome::Selected { .. } => choices.negative(false),
                _ => choices.negative(true),
            };
            return approval_decision(id, decision);
        }
        let decision = match outcome {
            PermissionOutcome::Selected { option }
                if matches!(option.0.as_str(), "accept" | "acceptForThread") =>
            {
                "accept"
            }
            PermissionOutcome::Selected { .. } => "decline",
            _ => "cancel",
        };
        self.decision(id, decision)
    }

    pub(super) fn decline(&self, id: &RequestId) -> Value {
        if let Self::Command(choices) = self {
            return approval_decision(id, choices.negative(false));
        }
        self.decision(id, "decline")
    }

    fn decision(&self, id: &RequestId, decision: &str) -> Value {
        match self {
            Self::FileChange => approval_decision(id, decision),
            Self::AdditionalPermissions(profile) => match profile {
                Ok(profile) if decision == "accept" => {
                    protocol::response(id, json!({ "permissions": profile, "scope": "turn" }))
                }
                _ => empty_permissions(id),
            },
            Self::McpElicitation => elicitation(id, decision),
            Self::McpQuestion(question) => {
                let label = if decision == "accept" {
                    "Allow"
                } else {
                    "Cancel"
                };
                protocol::response(
                    id,
                    json!({ "answers": { (question): { "answers": [label] } } }),
                )
            }
            Self::Command(_) => protocol::unsupported(id),
        }
    }

    pub(super) fn options(&self, has_grant: bool) -> Vec<PermissionOption> {
        let command = match self {
            Self::Command(choices) => Some(choices),
            _ => None,
        };
        let mut options = Vec::new();
        if command.is_none_or(|choices| choices.accept) {
            options.push(option(
                "accept",
                "Allow once",
                PermissionOptionKind::AllowOnce,
            ));
            if has_grant {
                options.push(option(
                    "acceptForThread",
                    "Allow for this thread",
                    PermissionOptionKind::AllowAlways,
                ));
            }
        }
        options.push(option(
            "decline",
            "Reject",
            PermissionOptionKind::RejectOnce,
        ));
        options
    }
}

pub(super) fn avcode_tool<'a>(
    server: Option<&str>,
    id: &RequestId,
    method: &str,
    params: &'a Value,
) -> Option<(&'a str, Value)> {
    let tool = params["_meta"]["tool_name"].as_str()?;
    if crate::permission_contract::conflict(params)
        || Some(params["serverName"].as_str()?) != server
        || !crate::tool_server::is_tool(tool)
        || contract::request_extras(&Kind::McpElicitation, params, false)
            .as_object()
            .is_some_and(|fields| !fields.is_empty())
        || !matches!(
            Kind::for_request(method, params),
            Some(Kind::McpElicitation)
        )
    {
        return None;
    }
    Some((
        tool,
        Kind::McpElicitation.answer(
            id,
            &PermissionOutcome::Selected {
                option: PermissionOptionId::new("accept"),
            },
        ),
    ))
}

pub(super) fn looks_like_mcp_approval(method: &str, params: &Value) -> bool {
    (method == ELICITATION && params["_meta"]["codex_approval_kind"] == "mcp_tool_call")
        || (method == USER_INPUT
            && params["questions"].as_array().is_some_and(|questions| {
                questions.iter().any(|question| {
                    question["id"]
                        .as_str()
                        .is_some_and(|id| id.starts_with("mcp_tool_call_approval_"))
                })
            }))
}

fn mcp_question(params: &Value) -> Option<&str> {
    let [question] = params["questions"].as_array()?.as_slice() else {
        return None;
    };
    let id = identity(question, "id")?;
    (id.starts_with("mcp_tool_call_approval_")
        && (params["isBlocking"].is_null() || params["isBlocking"] == true)
        && question["isSecret"] == false
        && question["isOther"] == false
        && question["options"].as_array().is_some_and(|options| {
            ["Allow", "Cancel"]
                .into_iter()
                .all(|label| options.iter().any(|option| option["label"] == label))
        }))
    .then_some(id)
}

fn option(id: &str, label: &str, kind: PermissionOptionKind) -> PermissionOption {
    PermissionOption {
        id: PermissionOptionId::new(id),
        label: label.into(),
        kind,
    }
}

pub(super) fn discard(id: &RequestId, method: &str, params: &Value) -> Value {
    if super::question::protected(method, params).is_some() {
        return super::question::decline(id, method);
    }
    match method {
        COMMAND => approval_decision(id, "decline"),
        FILE_CHANGE => approval_decision(id, "decline"),
        PERMISSIONS => empty_permissions(id),
        ELICITATION => elicitation(id, "decline"),
        USER_INPUT => mcp_question(params).map_or_else(
            || protocol::response(id, json!({ "answers": {} })),
            |question| Kind::McpQuestion(question.into()).decline(id),
        ),
        "execCommandApproval" | "applyPatchApproval" => {
            protocol::response(id, json!({ "decision": { "denied": { "rejection": "" } } }))
        }
        _ => protocol::unsupported(id),
    }
}

pub(super) fn is_approval(method: &str) -> bool {
    matches!(
        method,
        COMMAND | FILE_CHANGE | PERMISSIONS | "execCommandApproval" | "applyPatchApproval"
    )
}

pub(super) fn outside_notice(method: &str, id: ToolCallId) -> Option<ThreadEvent> {
    let kind = match method {
        COMMAND | "execCommandApproval" => "asked for command execution permission",
        FILE_CHANGE | "applyPatchApproval" => "asked for file change permission",
        PERMISSIONS => "asked for additional permissions",
        USER_INPUT | ELICITATION => {
            return Some(QuestionProblem::OutsideTurn.notice("Codex", None));
        }
        _ => return None,
    };
    let mut call = ToolCall::new(
        id,
        format!("Codex {kind} outside the running turn. avcode declined it."),
        ToolKind::Other,
    );
    call.status = ToolStatus::Failed;
    Some(ThreadEvent::ToolCall(call))
}

pub(super) fn outside_reply(id: &RequestId, method: &str, params: &Value) -> Value {
    if matches!(method, USER_INPUT | ELICITATION) {
        return super::question::decline(id, method);
    }
    discard(id, method, params)
}

fn approval_decision(id: &RequestId, decision: &str) -> Value {
    protocol::response(id, json!({ "decision": decision }))
}

fn empty_permissions(id: &RequestId) -> Value {
    // The shortest scope Codex accepts is a turn, and grants can widen its sandbox.
    protocol::response(id, json!({ "permissions": {}, "scope": "turn" }))
}

fn elicitation(id: &RequestId, action: &str) -> Value {
    let content = (action == "accept").then(|| json!({}));
    protocol::response(id, json!({ "action": action, "content": content }))
}

#[cfg(test)]
#[test]
fn an_accept_only_command_can_be_refused_by_request_id() {
    let params = json!({"availableDecisions":["accept"]});
    let kind = Kind::for_request(COMMAND, &params).unwrap();
    let id = protocol::request_id(&json!(42)).unwrap();
    assert_eq!(
        kind.answer(
            &id,
            &PermissionOutcome::Selected {
                option: PermissionOptionId::new("decline")
            }
        )["result"]["decision"],
        "decline"
    );
}
