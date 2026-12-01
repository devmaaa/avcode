use avcode_events::{Delegate, DelegationCall};
use avcode_mcp_bridge::wire::{Frame, MAX_FRAME, Reader};
use serde_json::{Value, json};

use super::super::protocol::{Action, Protocol};

#[test]
fn request_digest_uses_the_turn_and_typed_arguments() {
    use avcode_events::{Seq, TurnId};
    let turn = TurnId(Seq(4));
    let mut args = Delegate {
        task: "Review".into(),
        ..Delegate::default()
    };
    let id = super::super::request_id(turn, &args);
    assert_eq!(id.len(), 64);
    assert_eq!(id, super::super::request_id(turn, &args));
    assert_ne!(id, super::super::request_id(TurnId(Seq(5)), &args));
    args.task = "Test".into();
    assert_ne!(id, super::super::request_id(turn, &args));
}

fn send(protocol: &mut Protocol, request: &Value) -> Action {
    protocol.frame(&Frame::Line(serde_json::to_vec(request).unwrap()))
}

fn request(method: &str, params: Value) -> Value {
    let mut request = json!({"jsonrpc":"2.0","id":1,"method":method});
    request["params"] = params;
    request
}

fn reply(action: Action) -> Value {
    let Action::Reply(reply) = action else {
        panic!("expected reply")
    };
    reply
}

fn ready() -> Protocol {
    let mut protocol = Protocol::default();
    let _ = send(
        &mut protocol,
        &request("initialize", json!({"protocolVersion":"2025-11-25"})),
    );
    let initialized = send(
        &mut protocol,
        &json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    );
    assert!(matches!(initialized, Action::Ignore));
    protocol
}

#[test]
fn negotiated_clients_can_list_tools_and_unsolicited_responses_are_ignored() {
    let mut protocol = Protocol::default();
    let _ = send(
        &mut protocol,
        &request("initialize", json!({"protocolVersion":"2025-11-25"})),
    );
    let list = reply(send(&mut protocol, &request("tools/list", json!({}))));
    assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 4);
    for response in [
        json!({"jsonrpc":"2.0","id":"late","result":{}}),
        json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}),
    ] {
        assert!(matches!(send(&mut protocol, &response), Action::Ignore));
    }
}

#[test]
fn delegation_inputs_keep_visible_text_and_reply_content_is_one_sentence() {
    let params = json!({"name":"avcode_delegate","arguments":{
        "title":" Review\n\t changes\u{0000} ",
        "assignment":"Review.\nThen report.\u{001b}"
    }});
    let mut protocol = ready();
    let Action::Call {
        call: DelegationCall::Delegate(args),
        ..
    } = send(&mut protocol, &request("tools/call", params))
    else {
        panic!("expected typed delegation");
    };
    assert_eq!(args.title.as_deref(), Some("Review changes"));
    assert_eq!(args.task, "Review.\nThen report.");
    let result = super::super::tools::result(&Err(crate::delegation::policy::error(
        avcode_events::DelegationErrorCode::NoActiveTurn,
    )));
    assert_eq!(
        result["content"][0]["text"],
        "Delegation tools require an active root turn."
    );
    assert_eq!(result["structuredContent"]["code"], "no_active_turn");
}

#[test]
fn negotiates_supported_versions_and_uses_the_latest_supported_for_an_unknown_offer() {
    for (offered, expected) in [
        ("2024-11-05", "2024-11-05"),
        ("2025-03-26", "2025-03-26"),
        ("2025-06-18", "2025-06-18"),
        ("2025-11-25", "2025-11-25"),
        ("future", "2025-11-25"),
    ] {
        let mut protocol = Protocol::default();
        let initialize = request("initialize", json!({"protocolVersion":offered}));
        let response = reply(send(&mut protocol, &initialize));
        assert_eq!(response["result"]["protocolVersion"], expected);
        assert_eq!(
            response["result"]["serverInfo"],
            json!({"name":"avcode","version":env!("CARGO_PKG_VERSION")})
        );
        assert_eq!(
            reply(send(&mut protocol, &initialize))["error"]["code"],
            -32600
        );
    }
}

#[test]
fn protocol_table_for_malformed_and_unsupported_input() {
    let mut protocol = Protocol::default();
    for (frame, code) in [
        (Frame::Line(b"{".to_vec()), -32700),
        (Frame::Oversized, -32700),
        (Frame::Line(b"[]".to_vec()), -32600),
        (
            Frame::Line(br#"{"jsonrpc":"1.0","id":1,"method":"ping"}"#.to_vec()),
            -32600,
        ),
        (
            Frame::Line(br#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#.to_vec()),
            -32600,
        ),
    ] {
        assert_eq!(reply(protocol.frame(&frame))["error"]["code"], code);
    }
    for (method, expected) in [
        ("tools/list", -32002),
        ("tools/call", -32002),
        ("unknown", -32601),
        ("initialize", -32602),
    ] {
        let message = reply(send(&mut protocol, &request(method, json!({}))));
        assert_eq!(message["error"]["code"], expected);
    }
    assert_eq!(
        reply(send(&mut protocol, &request("ping", json!({}))))["result"],
        json!({})
    );
    assert!(matches!(
        send(
            &mut protocol,
            &json!({"jsonrpc":"2.0","method":"unsupported"})
        ),
        Action::Ignore
    ));
}

#[test]
fn lists_exact_tools_and_rejects_unexpected_arguments_by_name() {
    let mut protocol = ready();
    let list = reply(send(&mut protocol, &request("tools/list", json!({}))));
    let tools = list["result"]["tools"].as_array().unwrap();
    let names: Vec<_> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert_eq!(
        names,
        [
            "avcode_capabilities",
            "avcode_delegate",
            "avcode_status",
            "avcode_cancel"
        ]
    );
    for tool in tools {
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
        let request = request(
            "tools/call",
            json!({"name":tool["name"],"arguments":{"thread":"spoof"}}),
        );
        let result = reply(send(&mut protocol, &request));
        assert_eq!(
            result["result"]["structuredContent"]["code"],
            "invalid_argument"
        );
        assert!(
            result["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("thread")
        );
    }
}

#[test]
fn delegate_status_cancel_and_capabilities_are_typed_and_cancellation_is_a_notification() {
    let mut protocol = ready();
    for (tool, arguments, matches) in [
        (
            "avcode_capabilities",
            json!({}),
            DelegationCall::Capabilities,
        ),
        (
            "avcode_delegate",
            json!({"title":"Test","assignment":"Check tests."}),
            DelegationCall::Delegate(Delegate {
                title: Some("Test".into()),
                task: "Check tests.".into(),
                ..Delegate::default()
            }),
        ),
        (
            "avcode_status",
            json!({"delegation_id":"child"}),
            DelegationCall::Status {
                delegation: avcode_events::DelegationId("child".into()),
            },
        ),
        (
            "avcode_cancel",
            json!({"delegation_id":"child"}),
            DelegationCall::Cancel {
                delegation: avcode_events::DelegationId("child".into()),
            },
        ),
    ] {
        let params = json!({"name":tool,"arguments":arguments,"_meta":{"progressToken":"pending"}});
        let Action::Call { id, call, progress } =
            send(&mut protocol, &request("tools/call", params))
        else {
            panic!("expected typed tool call")
        };
        assert_eq!(call, matches);
        assert_eq!(id, 1);
        assert_eq!(progress, Some(json!("pending")));
    }
    let cancellation =
        json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":"one"}});
    assert!(matches!(send(&mut protocol, &cancellation), Action::Cancel(id) if id == "one"));
}

#[test]
fn missing_null_and_invalid_delegate_arguments_fail_at_the_protocol_boundary() {
    let mut protocol = ready();
    for (args, field) in [
        (json!({"assignment":"a"}), "title"),
        (json!({"title":"a","assignment":" "}), "assignment"),
        (
            json!({"title":"a","assignment":"b","permission_mode":"all"}),
            "permission_mode",
        ),
        (
            json!({"title":"a","assignment":"b","harness":"unknown"}),
            "harness",
        ),
        (
            json!({"title":"a","assignment":"b","request_id":null}),
            "request_id",
        ),
        (json!({"title":"a","assignment":"b","model":7}), "model"),
    ] {
        let params = json!({"name":"avcode_delegate","arguments":args});
        let result = reply(send(&mut protocol, &request("tools/call", params)));
        assert!(
            result["result"]["structuredContent"]["message"]
                .as_str()
                .unwrap()
                .contains(field)
        );
    }
}

#[tokio::test]
async fn oversized_lines_are_drained_and_a_later_frame_still_parses() {
    let mut contents = vec![b'x'; MAX_FRAME + 1];
    contents.extend_from_slice(b"\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n");
    let mut reader = Reader::default();
    let mut input = tokio::io::BufReader::with_capacity(37, contents.as_slice());
    let mut protocol = ready();
    let oversized = reader.read(&mut input).await.unwrap().unwrap();
    assert_eq!(reply(protocol.frame(&oversized))["error"]["code"], -32700);
    let ping = reader.read(&mut input).await.unwrap().unwrap();
    assert_eq!(reply(protocol.frame(&ping))["result"], json!({}));
    assert!(reader.read(&mut input).await.unwrap().is_none());
}
