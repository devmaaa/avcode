//! Pure JSON-RPC and MCP session decisions.

use avcode_events::DelegationCall;
use avcode_mcp_bridge::wire::{self, Frame};
use serde_json::{Value, json};

use super::{model_result, tools};

#[derive(Default)]
pub(super) enum Protocol {
    #[default]
    New,
    Negotiated,
    Ready,
}

#[derive(Debug)]
pub(super) enum Action {
    Reply(Value),
    Call {
        id: Value,
        call: DelegationCall,
        progress: Option<Value>,
    },
    Cancel(Value),
    Ignore,
}

impl Protocol {
    pub(super) fn frame(&mut self, frame: &Frame) -> Action {
        let request = match frame.parse() {
            Ok(request) => request,
            Err(failure) => return Action::Reply(failure),
        };
        if is_response(&request) {
            return Action::Ignore;
        }
        let Some((id, method)) = envelope(&request) else {
            return Action::Reply(wire::error(Value::Null, -32600, "Invalid request"));
        };
        let params = &request["params"];
        match id {
            None => self.notification(method, params),
            Some(id) => self.request(id.clone(), method, params),
        }
    }

    fn notification(&mut self, method: &str, params: &Value) -> Action {
        match method {
            "notifications/initialized" if matches!(self, Self::Negotiated) => *self = Self::Ready,
            "notifications/cancelled" => {
                if let Some(id) = params.get("requestId").filter(|id| valid_id(id)) {
                    return Action::Cancel(id.clone());
                }
            }
            _ => {}
        }
        Action::Ignore
    }

    fn request(&mut self, id: Value, method: &str, params: &Value) -> Action {
        let result = match method {
            "initialize" if matches!(self, Self::New) => {
                let Some(version) = params["protocolVersion"].as_str() else {
                    return Action::Reply(wire::error(id, -32602, "protocolVersion is required"));
                };
                *self = Self::Negotiated;
                wire::initialize(version)
            }
            "initialize" => return Action::Reply(wire::error(id, -32600, "Already initialized")),
            "ping" => json!({}),
            "tools/list" if !matches!(self, Self::New) => tools::catalog(),
            "tools/call" if matches!(self, Self::Ready) => return call(id, params),
            "tools/list" | "tools/call" => {
                return Action::Reply(wire::error(id, -32002, "MCP initialization is incomplete"));
            }
            _ => return Action::Reply(wire::error(id, -32601, "Method not found")),
        };
        Action::Reply(wire::response(id, result))
    }
}

fn is_response(message: &Value) -> bool {
    message["jsonrpc"] == "2.0"
        && message.get("method").is_none()
        && message
            .get("id")
            .is_some_and(|id| id.is_null() || valid_id(id))
        && (message.get("result").is_some() ^ message.get("error").is_some())
}

fn envelope(request: &Value) -> Option<(Option<&Value>, &str)> {
    let id = request.get("id");
    if request["jsonrpc"] != "2.0" || id.is_some_and(|id| !valid_id(id)) {
        return None;
    }
    Some((id, request["method"].as_str()?))
}

fn valid_id(value: &Value) -> bool {
    value.is_string() || value.is_i64() || value.is_u64()
}

fn call(id: Value, params: &Value) -> Action {
    let Some(name) = params["name"].as_str() else {
        return Action::Reply(wire::error(id, -32602, "Tool name is required"));
    };
    if !super::is_tool(name) {
        return Action::Reply(wire::error(id, -32602, "Unknown avcode tool"));
    }
    match tools::parse(name, params.get("arguments")) {
        Ok(call) => Action::Call {
            id,
            call,
            progress: params["_meta"]
                .get("progressToken")
                .filter(|token| valid_id(token))
                .cloned(),
        },
        Err(error) => Action::Reply(wire::response(id, model_result::result(&Err(error)))),
    }
}
