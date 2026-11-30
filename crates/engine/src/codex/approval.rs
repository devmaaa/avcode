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

const COMMAND: &str = "item/commandExecution/requestApproval";
const FILE_CHANGE: &str = "item/fileChange/requestApproval";
const PERMISSIONS: &str = "item/permissions/requestApproval";

pub(super) enum Kind {
    Command(CommandChoices),
    FileChange,
    AdditionalPermissions,
    McpElicitation,
    McpQuestion(String),
}

pub(super) struct CommandChoices {
    accept: bool,
    decline: bool,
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
            decline: offered("decline"),
            cancel: offered("cancel"),
        }
    }

    fn negative(&self, stop: bool) -> Option<&'static str> {
        if self.cancel && stop {
            Some("cancel")
        } else if self.decline {
            Some("decline")
        } else {
            self.cancel.then_some("cancel")
        }
    }
}

pub(super) struct Approval {
    pub(super) id: RequestId,
    pub(super) thread: String,
    pub(super) tool: ToolCallId,
    pub(super) details: PermissionDetails,
    pub(super) kind: Kind,
}

impl Kind {
    pub(super) fn for_request(method: &str, params: &Value) -> Option<Self> {
        match method {
            COMMAND => {
                let choices = CommandChoices::from_request(params);
                (choices.negative(false).is_some() || choices.accept)
                    .then_some(Self::Command(choices))
            }
            FILE_CHANGE => Some(Self::FileChange),
            PERMISSIONS => Some(Self::AdditionalPermissions),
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

    pub(super) fn answer(&self, id: &RequestId, outcome: &PermissionOutcome) -> Value {
        if let Self::Command(choices) = self {
            let decision = match outcome {
                PermissionOutcome::Selected { option }
                    if matches!(option.0.as_str(), "accept" | "acceptForThread")
                        && choices.accept =>
                {
                    Some("accept")
                }
                PermissionOutcome::Selected { option }
                    if option.0 == "cancel" && choices.cancel =>
                {
                    Some("cancel")
                }
                PermissionOutcome::Selected { .. } => choices.negative(false),
                _ => choices.negative(true),
            };
            return command_reply(id, decision);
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
            return command_reply(id, choices.negative(false));
        }
        self.decision(id, "decline")
    }

    fn decision(&self, id: &RequestId, decision: &str) -> Value {
        match self {
            Self::FileChange => approval_decision(id, decision),
            Self::AdditionalPermissions => empty_permissions(id),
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
        if command.is_none_or(|choices| choices.decline) {
            options.push(option(
                "decline",
                "Reject",
                PermissionOptionKind::RejectOnce,
            ));
        }
        if command.is_some_and(|choices| choices.cancel) {
            options.push(option(
                "cancel",
                "Reject and stop turn",
                PermissionOptionKind::RejectOnce,
            ));
        }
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
    if Some(params["serverName"].as_str()?) != server
        || !crate::tool_server::is_tool(tool)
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

fn mcp_question(params: &Value) -> Option<&str> {
    let [question] = params["questions"].as_array()?.as_slice() else {
        return None;
    };
    let id = identity(question, "id")?;
    (id.starts_with("mcp_tool_call_approval_")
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
        COMMAND => command_reply(id, CommandChoices::from_request(params).negative(false)),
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

fn command_reply(id: &RequestId, decision: Option<&str>) -> Value {
    decision.map_or_else(
        || protocol::unsupported(id),
        |decision| approval_decision(id, decision),
    )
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
