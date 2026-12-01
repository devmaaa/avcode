use std::path::Path;

use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};

use crate::{ProbeFailure, ProbeIoKind, json_object};

const PROTOCOL_VERSION: u32 = 1;

#[derive(Clone, Copy)]
pub(crate) enum Request {
    Initialize,
    NewSession,
}

impl Request {
    fn id(self) -> u64 {
        match self {
            Self::Initialize => 1,
            Self::NewSession => 2,
        }
    }

    fn validate(self, raw: &RawValue) -> Result<Message, ProbeFailure> {
        let bytes = raw.get().as_bytes();
        match self {
            Self::Initialize => {
                let result: Initialization = json_object::decode(bytes)?;
                if result.protocol_version != PROTOCOL_VERSION {
                    return Err(ProbeFailure::UnsupportedProtocolVersion {
                        version: result.protocol_version,
                    });
                }
                return Ok(Message::Initialized(result.agent_info.and_then(|agent| {
                    let agent: AgentInfo = serde_json::from_str(agent.get()).ok()?;
                    let AgentInfo { name, version } = agent;
                    crate::version::antigravity_handshake(&name, &version)
                })));
            }
            Self::NewSession => {
                let result: Session<'_> = json_object::decode(bytes)?;
                if result.session_id.trim().is_empty() {
                    return Err(ProbeFailure::UnrecognizedOutput);
                }
            }
        }
        Ok(Message::Accepted)
    }
}

pub(crate) fn initialize() -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": Request::Initialize.id(),
        "method": "initialize",
        "params": {
            "protocolVersion": PROTOCOL_VERSION,
            "clientCapabilities": {},
            "clientInfo": { "name": "avcode", "version": env!("CARGO_PKG_VERSION") }
        }
    })
}

pub(crate) fn new_session(directory: &Path) -> Result<Value, ProbeFailure> {
    let cwd = directory.to_str().ok_or(ProbeFailure::Io {
        kind: ProbeIoKind::InvalidInput,
    })?;
    Ok(json!({
        "jsonrpc": "2.0",
        "id": Request::NewSession.id(),
        "method": "session/new",
        "params": { "cwd": cwd, "mcpServers": [] }
    }))
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Message {
    Accepted,
    Initialized(Option<String>),
    AuthRequired,
    Notification,
}

#[derive(Deserialize)]
struct Envelope<'a> {
    jsonrpc: &'a str,
    id: Option<u64>,
    method: Option<&'a str>,
    #[serde(borrow)]
    result: Option<&'a RawValue>,
    #[serde(borrow)]
    error: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct Error<'a> {
    code: i64,
    #[serde(borrow)]
    message: &'a RawValue,
}

/// Interpret a single ACP frame and discard fields unrelated to discovery.
pub(crate) fn parse(bytes: &[u8], expected: Option<Request>) -> Result<Message, ProbeFailure> {
    let envelope: Envelope<'_> = json_object::decode(bytes)?;
    if envelope.jsonrpc != "2.0" {
        return Err(ProbeFailure::UnrecognizedOutput);
    }
    if matches!((envelope.id, envelope.method, envelope.result, envelope.error),
        (None, Some(method), None, None) if !method.is_empty())
    {
        return Ok(Message::Notification);
    }
    let request = expected
        .filter(|request| envelope.id == Some(request.id()))
        .ok_or(ProbeFailure::UnrecognizedOutput)?;
    match (envelope.method, envelope.result, envelope.error) {
        (None, Some(result), None) => request.validate(result),
        (None, None, Some(error)) => parse_error(error),
        _ => Err(ProbeFailure::UnrecognizedOutput),
    }
}

fn parse_error(raw: &RawValue) -> Result<Message, ProbeFailure> {
    let error: Error<'_> = json_object::decode(raw.get().as_bytes())?;
    if !error.message.get().starts_with('"') {
        return Err(ProbeFailure::UnrecognizedOutput);
    }
    if error.code == -32000 {
        Ok(Message::AuthRequired)
    } else {
        Err(ProbeFailure::ProtocolError { code: error.code })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Initialization {
    protocol_version: u32,
    agent_info: Option<Box<RawValue>>,
}

#[derive(Deserialize)]
struct AgentInfo {
    name: String,
    version: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Session<'a> {
    session_id: &'a str,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_the_response_and_ignores_auth_method_advertisements() {
        let input = br#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"authMethods":[{"id":"login"}]}}"#;
        assert_eq!(
            parse(input, Some(Request::Initialize)),
            Ok(Message::Initialized(None))
        );
        assert_eq!(
            parse(input, Some(Request::NewSession)),
            Err(ProbeFailure::UnrecognizedOutput)
        );
        assert_eq!(
            parse(
                br#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":2}}"#,
                Some(Request::Initialize)
            ),
            Err(ProbeFailure::UnsupportedProtocolVersion { version: 2 })
        );
        assert_eq!(
            parse(
                br#"{"jsonrpc":"2.0","id":2,"result":["garbage"]}"#,
                Some(Request::NewSession)
            ),
            Err(ProbeFailure::UnrecognizedOutput)
        );
    }

    #[test]
    fn only_an_explicit_auth_required_error_means_signed_out() {
        let input = br#"{"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"Authentication required"}}"#;
        assert!(matches!(
            parse(input, Some(Request::NewSession)),
            Ok(Message::AuthRequired)
        ));
        let input = br#"{"jsonrpc":"2.0","id":2,"error":{"code":-32603,"message":"Authentication required"}}"#;
        assert!(matches!(
            parse(input, Some(Request::NewSession)),
            Err(ProbeFailure::ProtocolError { code: -32603 })
        ));
        let input = br#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"session"},"error":{"code":-32000,"message":"Authentication required"}}"#;
        assert!(matches!(
            parse(input, Some(Request::NewSession)),
            Err(ProbeFailure::UnrecognizedOutput)
        ));
    }
}
