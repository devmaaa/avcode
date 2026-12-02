//! ACP v1's newline-delimited JSON-RPC envelope and outgoing messages.

use avcode_events::{PermissionOutcome, StopReason};
use serde_json::{Number, Value, json};

pub(super) const VERSION: u64 = 1;
pub(super) const PERMISSION: &str = "session/request_permission";
pub(super) const ELICITATION: &str = "elicitation/create";
pub(super) const PROMPT: &str = "session/prompt";
pub(super) const LOAD: &str = "session/load";
pub(super) const RESUME: &str = "session/resume";
pub(super) const UPDATE: &str = "session/update";
pub(super) const WITHDRAW: &str = "$/cancel_request";
pub(super) const AUTH_REQUIRED: i64 = -32000;
pub(super) const METHOD_NOT_FOUND: i64 = -32601;
pub(super) const RESOURCE_NOT_FOUND: i64 = -32002;
pub(super) const REQUEST_CANCELLED: i64 = -32800;
const INVALID_PARAMS: i64 = -32602;
pub(super) const INTERNAL_ERROR: i64 = -32603;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Id {
    Null,
    Number(i64),
    Text(String),
}

impl Id {
    pub(super) fn parse(value: &Value) -> Option<Self> {
        match value {
            Value::Null => Some(Self::Null),
            Value::Number(number) => number.as_i64().map(Self::Number),
            Value::String(text) => Some(Self::Text(text.clone())),
            _ => None,
        }
    }

    pub(super) fn value(&self) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Number(number) => json!(number),
            Self::Text(text) => json!(text),
        }
    }

    pub(super) fn key(&self) -> String {
        self.value().to_string()
    }
}

pub(super) enum Frame<'a> {
    Request {
        id: Id,
        method: &'a str,
        params: &'a Value,
    },
    UnsupportedRequestId(&'a Number),
    Notification {
        method: &'a str,
        params: &'a Value,
    },
    Response {
        id: Id,
        result: Result<&'a Value, i64>,
    },
}

pub(super) fn frame(value: &Value) -> Option<Frame<'_>> {
    if value["jsonrpc"] != "2.0" {
        return None;
    }
    let id = value.get("id");
    let result = value.get("result");
    let error = value.get("error");
    match (value.get("method"), id, result, error) {
        (Some(method), id, None, None) => {
            let method = method.as_str().filter(|method| !method.is_empty())?;
            let params = &value["params"];
            match id {
                Some(Value::Number(number)) if !number.is_i64() => {
                    Some(Frame::UnsupportedRequestId(number))
                }
                Some(id) => Some(Frame::Request {
                    id: Id::parse(id)?,
                    method,
                    params,
                }),
                None => Some(Frame::Notification { method, params }),
            }
        }
        (None, Some(id), Some(result), None) => Some(Frame::Response {
            id: Id::parse(id)?,
            result: Ok(result),
        }),
        (None, Some(id), None, Some(error)) if error.is_object() => Some(Frame::Response {
            id: Id::parse(id)?,
            result: Err(error["code"].as_i64().unwrap_or(INTERNAL_ERROR)),
        }),
        _ => None,
    }
}

/// A malformed reply can fail only the operation it clearly addresses.
pub(super) fn addresses_response(value: &Value, expected: &Id) -> bool {
    value.get("method").is_none() && value.get("id").and_then(Id::parse).as_ref() == Some(expected)
}

/// Invalid callbacks can get an error response. Malformed responses are
/// discarded so an error from the peer never starts an error-response loop.
pub(super) fn invalid_callback(value: &Value) -> Option<Value> {
    let id = value.get("id");
    let request_like = value.get("method").is_some() && id.is_some()
        || id.is_some() && value.get("result").is_none() && value.get("error").is_none();
    if value.is_array() || request_like {
        let id = id
            .filter(|id| id.is_string() || id.is_number())
            .unwrap_or(&Value::Null);
        Some(invalid_request(id))
    } else {
        None
    }
}

pub(super) fn malformed_error(value: &Value) -> bool {
    let error = &value["error"];
    error.is_object() && (!error["message"].is_string() || !error["code"].is_i64())
}

pub(super) fn has_extra(value: &Value, known: &[&str]) -> bool {
    value.as_object().is_some_and(|fields| {
        fields
            .keys()
            .any(|key| key != "_meta" && !known.contains(&key.as_str()))
    })
}

pub(super) fn request(id: i64, method: &str, params: Value) -> Value {
    let mut message = json!({"jsonrpc": "2.0", "id": id, "method": method});
    message["params"] = params;
    message
}

pub(super) fn initialize() -> Value {
    json!({
        "protocolVersion": VERSION,
        "clientInfo": { "name": "avcode", "version": env!("CARGO_PKG_VERSION") },
        "clientCapabilities": {
            "fs": { "readTextFile": false, "writeTextFile": false },
            "terminal": false,
            "subagents": {},
            "session": {"compaction": {}},
            "elicitation": { "form": {} }
        }
    })
}

pub(super) fn prompt(session: &str, text: &str) -> Value {
    json!({"sessionId": session, "prompt": [{"type": "text", "text": text}]})
}

pub(super) fn cancel(session: &str) -> Value {
    json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}})
}

pub(super) fn method_not_found(id: &Id) -> Value {
    error(id, METHOD_NOT_FOUND, "Method not found")
}

pub(super) fn invalid_params(id: &Id) -> Value {
    error(id, INVALID_PARAMS, "Invalid params")
}

pub(super) fn unsupported_request_id(id: &Number) -> Value {
    invalid_request(&Value::Number(id.clone()))
}

fn invalid_request(id: &Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32600, "message": "Invalid request"}})
}

fn error(id: &Id, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id.value(), "error": {"code": code, "message": message}})
}

pub(super) fn permission_answer(id: &Id, outcome: &PermissionOutcome) -> Value {
    let outcome = match outcome {
        PermissionOutcome::Selected { option } => {
            json!({"outcome": "selected", "optionId": option.0})
        }
        PermissionOutcome::Cancelled | PermissionOutcome::Unknown => {
            json!({"outcome": "cancelled"})
        }
    };
    json!({"jsonrpc": "2.0", "id": id.value(), "result": {"outcome": outcome}})
}

pub(super) fn stop_reason(result: &Value) -> Option<StopReason> {
    Some(match result["stopReason"].as_str()? {
        "end_turn" => StopReason::Completed,
        "max_tokens" => StopReason::MaxTokens,
        "max_turn_requests" => StopReason::MaxTurnRequests,
        "refusal" => StopReason::Refusal,
        "cancelled" => StopReason::Cancelled,
        _ => StopReason::Unknown,
    })
}
