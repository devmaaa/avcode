//! The serialized form of the boundary types. Thread logs written today must
//! read in every later avcode, so these tests pin the JSON exactly; a change
//! that breaks one of them breaks old logs.

use avcode_events::{
    Command, DriverSpec, EngineEvent, PermissionId, PermissionOptionId, PermissionOutcome,
    RequestId, Seq, StopReason, ThreadEvent, ThreadId, ThreadLogEntry, ToolCall, ToolCallContent,
    ToolCallId, ToolCallUpdate, ToolKind, ToolStatus,
};
use serde_json::{Value, json};

fn round_trip<T>(value: &T) -> Value
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let json = serde_json::to_value(value).expect("serializes");
    let back: T = serde_json::from_value(json.clone()).expect("deserializes");
    assert_eq!(&back, value);
    json
}

#[test]
fn thread_events_have_a_fixed_shape() {
    assert_eq!(
        round_trip(&ThreadEvent::MessageChunk {
            text: "**bo".into()
        }),
        json!({ "type": "message_chunk", "text": "**bo" })
    );

    let mut call = ToolCall::new(ToolCallId::new("t1"), "Read main.rs", ToolKind::Read);
    call.raw_input = Some(r#"{"path":"main.rs"}"#.into());
    assert_eq!(
        round_trip(&ThreadEvent::ToolCall(call)),
        json!({
            "type": "tool_call",
            "id": "t1",
            "title": "Read main.rs",
            "kind": "read",
            "status": "pending",
            "raw_input": "{\"path\":\"main.rs\"}",
        })
    );

    let update = ToolCallUpdate::new(ToolCallId::new("t1"))
        .status(ToolStatus::InProgress)
        .content(vec![ToolCallContent::Terminal {
            output: "ok".into(),
        }]);
    assert_eq!(
        round_trip(&ThreadEvent::ToolCallUpdate(update)),
        json!({
            "type": "tool_call_update",
            "id": "t1",
            "status": "in_progress",
            "content": [{ "type": "terminal", "output": "ok" }],
        })
    );

    assert_eq!(
        round_trip(&ThreadEvent::PermissionResolved {
            id: PermissionId::new("p1"),
            outcome: PermissionOutcome::Selected {
                option: PermissionOptionId::new("allow"),
            },
        }),
        json!({
            "type": "permission_resolved",
            "id": "p1",
            "outcome": { "outcome": "selected", "option": "allow" },
        })
    );

    assert_eq!(
        round_trip(&ThreadEvent::TurnEnd {
            reason: StopReason::Cancelled,
            detail: None,
        }),
        json!({ "type": "turn_end", "reason": "cancelled" })
    );
}

#[test]
fn engine_events_and_commands_have_a_fixed_shape() {
    let entry = ThreadLogEntry {
        seq: Seq(7),
        time_ms: 1_700_000_000_000,
        event: ThreadEvent::ThoughtChunk { text: "hm".into() },
    };
    assert_eq!(
        round_trip(&EngineEvent::Thread {
            thread: ThreadId::new("th"),
            entry,
        }),
        json!({
            "type": "thread",
            "thread": "th",
            "entry": {
                "seq": 7,
                "time_ms": 1_700_000_000_000_u64,
                "event": { "type": "thought_chunk", "text": "hm" },
            },
        })
    );

    assert_eq!(
        round_trip(&Command::StartThread {
            request: RequestId(3),
            driver: DriverSpec::Scripted {
                script: "markdown-tour".into(),
            },
            parent: None,
        }),
        json!({
            "type": "start_thread",
            "request": 3,
            "driver": { "driver": "scripted", "script": "markdown-tour" },
        })
    );
}

#[test]
fn unknown_variants_read_as_unknown() {
    let event: ThreadEvent =
        serde_json::from_value(json!({ "type": "hologram", "colour": "teal" })).unwrap();
    assert_eq!(event, ThreadEvent::Unknown);

    let event: EngineEvent = serde_json::from_value(json!({ "type": "weather" })).unwrap();
    assert_eq!(event, EngineEvent::Unknown);

    let command: Command = serde_json::from_value(json!({ "type": "dance" })).unwrap();
    assert_eq!(command, Command::Unknown);

    let call: ToolCall = serde_json::from_value(json!({
        "id": "t1",
        "title": "Teleport",
        "kind": "teleport",
        "status": "quantum",
        "content": [{ "type": "hologram" }],
    }))
    .unwrap();
    assert_eq!(call.kind, ToolKind::Other);
    assert_eq!(call.status, ToolStatus::Unknown);
    assert_eq!(call.content, vec![ToolCallContent::Unknown]);

    let reason: StopReason = serde_json::from_value(json!("ran_out_of_coffee")).unwrap();
    assert_eq!(reason, StopReason::Unknown);
}

#[test]
fn unknown_fields_are_ignored_and_missing_optional_fields_default() {
    let event: ThreadEvent = serde_json::from_value(json!({
        "type": "tool_call",
        "id": "t1",
        "title": "Run tests",
        "added_in_a_later_version": [1, 2, 3],
    }))
    .unwrap();
    let ThreadEvent::ToolCall(call) = event else {
        panic!("expected a tool call, got {event:?}");
    };
    assert_eq!(call.kind, ToolKind::Other);
    assert_eq!(call.status, ToolStatus::Pending);
    assert!(call.content.is_empty());
    assert!(call.raw_output.is_none());
}

#[test]
fn tool_call_updates_replace_only_present_fields() {
    let mut call = ToolCall::new(ToolCallId::new("t1"), "Edit lib.rs", ToolKind::Edit);
    call.apply(&ToolCallUpdate::new(ToolCallId::new("t1")).status(ToolStatus::InProgress));
    assert_eq!(call.status, ToolStatus::InProgress);
    assert_eq!(call.title, "Edit lib.rs");

    let content = vec![ToolCallContent::Text {
        text: "done".into(),
    }];
    call.apply(
        &ToolCallUpdate::new(ToolCallId::new("t1"))
            .status(ToolStatus::Completed)
            .content(content.clone()),
    );
    assert_eq!(call.status, ToolStatus::Completed);
    assert_eq!(call.content, content);
    assert!(call.status.is_finished());
}
