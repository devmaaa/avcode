//! The model-facing catalog and its strict argument parser.

use avcode_events::{
    Delegate, DelegationAnswer, DelegationCall, DelegationError, DelegationErrorCode, DelegationId,
    DelegationReply,
};
use avcode_mcp_bridge::wire;
use serde_json::{Map, Value, json};

use crate::delegation::policy::visible_text;

use super::registration::{CANCEL, CAPABILITIES, DELEGATE, STATUS};

const CAPABILITIES_TEXT: &str = "Check available harnesses, models, remaining child slots and the permission ceiling before delegating. Use delegation for independent work with a clear assignment when it saves time or adds an independent check. Keep small tasks and work that needs your immediate context in this thread.";
const DELEGATE_TEXT: &str = "Start a child thread on a self-contained assignment. Harness and model are optional and default to the first available target. Use a permission mode at or below the parent's ceiling. The call stays open while the person decides, if needed, and returns when the child starts. Results arrive later in a message. Continue independent work or end your turn. Do not poll for results. Retry delivery with the same arguments and, if supplied, the same request_id. For invalid_argument, fix the named input. For no_active_turn, call during an active root turn. For request_conflict, restore the original arguments or use a new ID for different work. For harness_unavailable or model_unsupported, check capabilities and choose an available target. On person_refused, continue yourself or ask the person. Their refusal is final for this assignment in this turn, so do not request it again. On permission_ceiling, retry only if delegation is allowed with a permission_mode at or below the ceiling reported by avcode_capabilities. On limit_reached, continue yourself or let outstanding work finish. On storage_unavailable or engine_unavailable, continue without delegation.";
const STATUS_TEXT: &str = "Inspect one delegation belonging to this thread, for example when the person asks about it. Results arrive as a message by themselves. Do not poll. For not_found, check the delegation ID from the launch result. For no_active_turn, call from an active root turn. For invalid_argument, fix the named input. On storage_unavailable or engine_unavailable, continue without this lookup.";
const CANCEL_TEXT: &str = "Stop a delegation belonging to this thread when its assignment is no longer wanted. Use the delegation ID returned by the launch. For not_found, check that ID. For no_active_turn, call from an active root turn. For invalid_argument, fix the named input. On storage_unavailable or engine_unavailable, tell the person the stop could not be confirmed.";

const DELEGATE_FIELDS: &[&str] = &[
    "title",
    "assignment",
    "harness",
    "model",
    "permission_mode",
    "request_id",
];
const HARNESSES: &[&str] = &["claude_code", "codex", "antigravity"];
const MODES: &[&str] = &[
    "read_only",
    "ask",
    "accept_edits",
    "auto_review",
    "full_access",
];

pub(super) fn catalog() -> Value {
    let reference = json!({"delegation_id":{"type":"string","minLength":1,"maxLength":64}});
    let delegate = json!({
        "title":{"type":"string","minLength":1,"maxLength":120},
        "assignment":{"type":"string","minLength":1,"maxLength":16384},
        "harness":{"type":"string","enum":HARNESSES},
        "model":{"type":"string","minLength":1,"maxLength":256},
        "permission_mode":{"type":"string","enum":MODES},
        "request_id":{"type":"string","minLength":1,"maxLength":64}
    });
    json!({"tools":[
        definition(CAPABILITIES, CAPABILITIES_TEXT, &json!({}), &[]),
        definition(DELEGATE, DELEGATE_TEXT, &delegate, &["title","assignment"]),
        definition(STATUS, STATUS_TEXT, &reference, &["delegation_id"]),
        definition(CANCEL, CANCEL_TEXT, &reference, &["delegation_id"])
    ]})
}

fn definition(name: &str, description: &str, properties: &Value, required: &[&str]) -> Value {
    json!({"name":name,"description":description,"inputSchema":{
        "type":"object","properties":properties,"required":required,"additionalProperties":false}})
}

fn invalid(message: impl Into<String>) -> DelegationError {
    DelegationError {
        code: DelegationErrorCode::InvalidArgument,
        message: message.into(),
        refusal: None,
    }
}

pub(super) fn parse(
    name: &str,
    arguments: Option<&Value>,
) -> Result<DelegationCall, DelegationError> {
    let fields = match name {
        CAPABILITIES => &[][..],
        DELEGATE => DELEGATE_FIELDS,
        STATUS | CANCEL => &["delegation_id"],
        _ => return Err(invalid("Unknown avcode tool.")),
    };
    let empty = Map::new();
    let args = match arguments {
        None => &empty,
        Some(value) => value
            .as_object()
            .ok_or_else(|| invalid("arguments must be an object."))?,
    };
    if let Some(key) = args.keys().find(|key| !fields.contains(&key.as_str())) {
        // Keep an untrusted field name on one line and out of engine logs.
        let key: String = key
            .chars()
            .take(80)
            .flat_map(char::escape_default)
            .collect();
        return Err(invalid(format!("Unknown argument: {key}.")));
    }
    match name {
        CAPABILITIES => Ok(DelegationCall::Capabilities),
        DELEGATE => parse_delegate(args).map(DelegationCall::Delegate),
        _ => {
            let delegation = DelegationId(required_text(args, "delegation_id", 64)?);
            Ok(if name == STATUS {
                DelegationCall::Status { delegation }
            } else {
                DelegationCall::Cancel { delegation }
            })
        }
    }
}

fn parse_delegate(args: &Map<String, Value>) -> Result<Delegate, DelegationError> {
    let title = required_text(args, "title", 120)?;
    let title = visible_text(&title)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let assignment = required_text(args, "assignment", 16 * 1024)?;
    let assignment = visible_text(&assignment);
    if title.is_empty() || assignment.trim().is_empty() {
        return Err(invalid(if title.is_empty() {
            "title must contain visible text."
        } else {
            "assignment must contain visible text."
        }));
    }
    Ok(Delegate {
        client_request_id: optional_text(args, "request_id", 64)?.unwrap_or_default(),
        task: assignment,
        title: Some(title),
        harness: optional_enum(args, "harness", HARNESSES)?,
        model: optional_text(args, "model", 256)?,
        permission_mode: optional_enum(args, "permission_mode", MODES)?,
    })
}

fn required_text(
    args: &Map<String, Value>,
    field: &str,
    limit: usize,
) -> Result<String, DelegationError> {
    optional_text(args, field, limit)?.ok_or_else(|| invalid(format!("Missing argument: {field}.")))
}

fn optional_text(
    args: &Map<String, Value>,
    field: &str,
    limit: usize,
) -> Result<Option<String>, DelegationError> {
    args.get(field)
        .map(|arg| {
            arg.as_str()
                .filter(|text| !text.trim().is_empty() && text.len() <= limit)
                .map(str::to_owned)
                .ok_or_else(|| {
                    invalid(format!(
                        "{field} must be nonempty text of at most {limit} bytes."
                    ))
                })
        })
        .transpose()
}

fn optional_enum<T: serde::de::DeserializeOwned>(
    args: &Map<String, Value>,
    field: &str,
    choices: &[&str],
) -> Result<Option<T>, DelegationError> {
    args.get(field)
        .map(|value| {
            value
                .as_str()
                .filter(|choice| choices.contains(choice))
                .and_then(|_| serde_json::from_value(value.clone()).ok())
                .ok_or_else(|| invalid(format!("{field} must be one of {}.", choices.join(", "))))
        })
        .transpose()
}

pub(super) fn result(reply: &DelegationReply) -> Value {
    let structured = match reply {
        Ok(answer) => serde_json::to_value(answer),
        Err(failure) => serde_json::to_value(failure),
    };
    let Ok(structured) = structured else {
        return wire::tool_error(
            "storage_unavailable",
            "The delegation result could not be encoded.",
        );
    };
    let sentence = match reply {
        Ok(DelegationAnswer::Capabilities(_)) => {
            "Here are the available delegation targets, limits and permission ceiling."
        }
        Ok(DelegationAnswer::Delegated { .. }) => {
            "The child thread started and will report its result in a later message."
        }
        Ok(DelegationAnswer::Status { .. }) => "Here is the current status of the delegation.",
        Ok(DelegationAnswer::Cancelled { .. }) => {
            "The engine processed the stop request for this delegation."
        }
        Ok(DelegationAnswer::Unknown) => "The engine returned an unrecognized delegation result.",
        Err(failure) => failure.message.as_str(),
    };
    wire::tool_result(structured, sentence, reply.is_err())
}
