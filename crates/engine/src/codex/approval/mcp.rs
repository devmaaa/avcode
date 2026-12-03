//! Evidence a Codex callback supplies about the tool call it would allow.

use avcode_events::{PermissionIssue, ToolCallId};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::permission_contract::{conflict, optional, path};

use super::{Kind, contract};

const QUESTION_PREFIX: &str = "mcp_tool_call_approval_";

pub(in crate::codex) struct Request {
    pub item: Option<ToolCallId>,
    pub server: Option<String>,
    pub tool: Option<String>,
    pub arguments: Option<[u8; 32]>,
    pub environment: Option<Value>,
    pub extras: Value,
}

pub(in crate::codex) struct Waiting {
    pub turn: String,
    pub request: Request,
}

impl Request {
    pub(in crate::codex) fn from_callback(
        params: &Value,
        kind: &Kind,
        addressed: &ToolCallId,
    ) -> Result<Self, PermissionIssue> {
        let invalid = PermissionIssue::Invalid;
        if conflict(params) || !optional(&params["environmentId"], path) {
            return Err(invalid);
        }
        let item = match kind {
            Kind::McpQuestion(question) => {
                let item = params["itemId"].as_str().ok_or(invalid)?;
                if question.strip_prefix(QUESTION_PREFIX) != Some(item) {
                    return Err(invalid);
                }
                Some(addressed.clone())
            }
            Kind::McpElicitation => None,
            _ => return Err(invalid),
        };
        let metadata = &params["_meta"];
        let server = same([params.get("serverName"), params.get("server")], path)?;
        if item.is_none() && params.get("serverName").is_none() {
            return Err(invalid);
        }
        let tool = same(
            [
                params.get("toolName"),
                params.get("tool"),
                metadata.get("tool_name"),
            ],
            path,
        )?;
        let arguments = same([params.get("arguments"), metadata.get("arguments")], |_| {
            true
        })?;
        Ok(Self {
            item,
            server: server.and_then(Value::as_str).map(str::to_owned),
            tool: tool.and_then(Value::as_str).map(str::to_owned),
            arguments: arguments.map(|value| arguments_digest(&value.to_string())),
            environment: params.get("environmentId").cloned(),
            extras: contract::request_extras(kind, params, false),
        })
    }
}

fn same<const N: usize>(
    fields: [Option<&Value>; N],
    valid: impl FnOnce(&Value) -> bool,
) -> Result<Option<&Value>, PermissionIssue> {
    let mut fields = fields.into_iter().flatten();
    let Some(first) = fields.next() else {
        return Ok(None);
    };
    if valid(first) && fields.all(|other| other == first) {
        Ok(Some(first))
    } else {
        Err(PermissionIssue::Invalid)
    }
}

/// Both sides use the same JSON representation as the tool's reviewed input.
/// Keep a fixed-size comparison value alongside a running call.
pub(in crate::codex) fn arguments_digest(serialized: &str) -> [u8; 32] {
    Sha256::digest(serialized.as_bytes()).into()
}
