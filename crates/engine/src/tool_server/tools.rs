//! The model-facing catalog and its strict argument parser.

use avcode_events::{Delegate, DelegationCall, DelegationError, DelegationErrorCode, DelegationId};
use serde_json::{Map, Value, json};

use crate::delegation::policy::{MODEL_ID_BYTES, TITLE_CHARS, title_limit_error, visible_text};

use super::registration::{CANCEL, CAPABILITIES, DELEGATE, STATUS};

const CAPABILITIES_TEXT: &str =
    "Choose another harness, model ID or permission mode. Shows remaining child slots.";
const DELEGATE_TEXT: &str = "Start a child thread on a self-contained assignment that would take long here or needs an independent check. Keep small tasks in this thread. Omit harness, model and permission_mode for defaults. Waits for permission if needed. Results arrive later in a message. Do not poll. Retry delivery in the same turn with identical arguments.";
const STATUS_TEXT: &str = "Inspect a delegation by ID when asked. Do not poll for results.";
const CANCEL_TEXT: &str = "Stop an assignment using the ID returned by avcode_delegate.";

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
        "title":{"type":"string","minLength":1,"maxLength":TITLE_CHARS},
        "assignment":{"type":"string","minLength":1,"maxLength":16384},
        "harness":{"type":"string","enum":HARNESSES},
        "model":{"type":"string","minLength":1,"maxLength":MODEL_ID_BYTES},
        "permission_mode":{"type":"string","enum":MODES},
        "request_id":{"type":"string","minLength":1,"maxLength":64}
    });
    let mut catalogue = json!({"tools":[
        definition(CAPABILITIES, CAPABILITIES_TEXT, &json!({}), &[]),
        definition(DELEGATE, DELEGATE_TEXT, &delegate, &["title","assignment"]),
        definition(STATUS, STATUS_TEXT, &reference, &["delegation_id"]),
        definition(CANCEL, CANCEL_TEXT, &reference, &["delegation_id"])
    ]});
    // Other workspace crates can enable serde_json's preserve_order feature.
    catalogue.sort_all_objects();
    catalogue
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
        _ => return Err(invalid("Use a tool name from the catalogue.")),
    };
    let empty = Map::new();
    let args = match arguments {
        None => &empty,
        Some(value) => value
            .as_object()
            .ok_or_else(|| invalid("Pass arguments as an object."))?,
    };
    if args.keys().any(|key| !fields.contains(&key.as_str())) {
        return Err(invalid("Remove arguments outside the tool schema."));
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
    let title = args
        .get("title")
        .ok_or_else(|| invalid("Supply the title argument."))?
        .as_str()
        .filter(|text| !text.trim().is_empty() && text.chars().count() <= TITLE_CHARS)
        .ok_or_else(title_limit_error)?;
    let title = visible_text(title)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let assignment = required_text(args, "assignment", 16 * 1024)?;
    let assignment = visible_text(&assignment);
    if title.is_empty() || assignment.trim().is_empty() {
        return Err(invalid(if title.is_empty() {
            "Supply a title with visible text."
        } else {
            "Supply an assignment with visible text."
        }));
    }
    Ok(Delegate {
        client_request_id: optional_text(args, "request_id", 64)?.unwrap_or_default(),
        task: assignment,
        title: Some(title),
        harness: optional_enum(args, "harness", HARNESSES)?,
        model: optional_text(args, "model", MODEL_ID_BYTES)?,
        permission_mode: optional_enum(args, "permission_mode", MODES)?,
    })
}

fn required_text(
    args: &Map<String, Value>,
    field: &str,
    limit: usize,
) -> Result<String, DelegationError> {
    optional_text(args, field, limit)?
        .ok_or_else(|| invalid(format!("Supply the {field} argument.")))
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
                        "Use nonempty text of at most {limit} bytes for {field}."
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
                .ok_or_else(|| invalid(format!("Set {field} to one of {}.", choices.join(", "))))
        })
        .transpose()
}
