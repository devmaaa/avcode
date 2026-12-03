//! The app-server envelope and the requests avcode sends over stdio.

use serde_json::{Value, json};

use super::{error::Error, settings::Settings};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) enum RequestId {
    Number(serde_json::Number),
    Text(String),
}

impl RequestId {
    pub(super) fn key(&self) -> String {
        match self {
            Self::Number(id) => format!("number:{id}"),
            Self::Text(id) => format!("string:{id}"),
        }
    }

    fn value(&self) -> Value {
        match self {
            Self::Number(id) => Value::Number(id.clone()),
            Self::Text(id) => Value::String(id.clone()),
        }
    }
}

pub(super) fn request_id(value: &Value) -> Option<RequestId> {
    match value {
        Value::Number(id) if id.is_u64() || id.is_i64() => Some(RequestId::Number(id.clone())),
        Value::String(id) => Some(RequestId::Text(id.clone())),
        _ => None,
    }
}

pub(super) enum Message {
    Response {
        id: u64,
        result: Result<Value, Value>,
    },
    Notification {
        method: String,
        params: Value,
    },
    Request {
        id: RequestId,
        method: String,
        params: Value,
    },
}

impl Message {
    pub(super) fn decode(line: &[u8]) -> Option<(Self, bool)> {
        let value = crate::permission_contract::decode(line).ok()?;
        let Value::Object(mut fields) = value else {
            return None;
        };
        fields.remove("jsonrpc");
        let id = fields.remove("id");
        let message = match fields.remove("method") {
            Some(Value::String(method)) => {
                let params = fields.remove("params").unwrap_or(Value::Null);
                match id {
                    Some(id) => Self::Request {
                        id: request_id(&id)?,
                        method,
                        params,
                    },
                    None => Self::Notification { method, params },
                }
            }
            Some(_) => return None,
            None => Self::Response {
                id: id?.as_u64()?,
                result: match (fields.remove("result"), fields.remove("error")) {
                    (Some(result), None) => Ok(result),
                    (None, Some(error)) => Err(error),
                    _ => return None,
                },
            },
        };
        Some((message, !fields.is_empty()))
    }
}

pub(super) fn initialize() -> Value {
    json!({
        "clientInfo": { "name": "avcode", "title": "avcode", "version": env!("CARGO_PKG_VERSION") },
        "capabilities": { "optOutNotificationMethods": ["turn/diff/updated"] }
    })
}

pub(super) fn require_turn_identity(result: &Value) -> Result<(), Error> {
    // The app-server user agent starts with its originator and CLI version.
    let version = result["userAgent"]
        .as_str()
        .and_then(|agent| agent.split_ascii_whitespace().next())
        .and_then(|product| product.split_once('/'))
        .and_then(|(_, version)| crate::harness_version::supported_codex(version));
    if version == Some(true) {
        Ok(())
    } else {
        Err(Error::UnsupportedVersion)
    }
}

pub(super) fn request(id: u64, method: &str, params: Value) -> Value {
    let mut request = json!({ "id": id, "method": method });
    request["params"] = params;
    request
}

pub(super) fn initialized() -> Value {
    json!({ "method": "initialized" })
}

pub(super) fn list_models(cursor: Option<&str>) -> Value {
    let mut params = json!({ "includeHidden": false });
    if let Some(cursor) = cursor {
        params["cursor"] = json!(cursor);
    }
    params
}

pub(super) fn thread_params(cwd: &str, settings: Settings, resume: Option<&str>) -> Value {
    // Codex goals can start another turn when the thread becomes idle.
    let mut params = json!({
        "cwd": cwd,
        "sandbox": settings.sandbox_mode(),
        "approvalPolicy": settings.policy,
        "approvalsReviewer": settings.reviewer,
        "config": settings.thread_config(),
    });
    if let Some(id) = resume {
        params["threadId"] = json!(id);
        params["excludeTurns"] = json!(true);
    }
    params
}

pub(super) fn start_turn(
    thread: &str,
    root: &str,
    text: &str,
    cwd: &str,
    settings: Settings,
) -> Value {
    json!({
        "threadId": thread,
        "rootTurnId": root,
        "cwd": cwd,
        "input": [{ "type": "text", "text": text, "text_elements": [] }],
        "sandboxPolicy": settings.sandbox_policy(cwd),
        "approvalPolicy": settings.policy,
        "approvalsReviewer": settings.reviewer,
    })
}

pub(super) fn set_client_input(params: &mut Value, id: &str) {
    params["clientUserMessageId"] = json!(id);
}

pub(super) fn interrupt(thread: &str, turn: &str) -> Value {
    json!({ "threadId": thread, "turnId": turn })
}

pub(super) fn response(id: &RequestId, result: Value) -> Value {
    let mut response = json!({ "id": id.value() });
    response["result"] = result;
    response
}

pub(super) fn unsupported(id: &RequestId) -> Value {
    json!({ "id": id.value(), "error": { "code": -32601, "message": "Unsupported server request" } })
}

pub(super) fn identity<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    let id = value.get(key)?.as_str()?;
    crate::thread_log::bounded_harness_id(id).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialization_opts_out_of_aggregate_turn_diffs() {
        assert_eq!(
            initialize()["capabilities"]["optOutNotificationMethods"],
            json!(["turn/diff/updated"])
        );
    }
    #[test]
    fn version_floor_is_checked_at_the_handshake() {
        for (version, accepted) in crate::harness_version::CODEX_VERSIONS {
            let result = json!({"userAgent": format!("codex_cli_rs/{version} (stand-in)")});
            // Trailing whitespace delimits the launcher's version in the user agent.
            let accepted = accepted == Some(true) || matches!(version, "0.171.0 " | "0.171.0\n");
            assert_eq!(
                require_turn_identity(&result).is_ok(),
                accepted,
                "{version}"
            );
        }
    }
}
