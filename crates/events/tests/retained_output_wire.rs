#![allow(clippy::unwrap_used)]

use avcode_events::{Command, EngineEvent, ThreadEvent};
use serde_json::{Value, json};

fn round_trip<T: serde::de::DeserializeOwned + serde::Serialize>(json: &Value) {
    let value: T = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(&serde_json::to_value(value).unwrap(), json);
}

#[test]
fn previews_and_tool_content_receipts_are_pinned() {
    round_trip::<ThreadEvent>(&json!({
        "type": "tool_call_update",
        "id": "edit",
        "content": [{"type":"truncated","original_bytes":80070,"omitted_bytes":80056}],
        "payload": {"content_at":19,"raw_input_at":19,"raw_input_bytes":80002}
    }));
    round_trip::<ThreadEvent>(&json!({
        "type": "tool_call_update",
        "id": "read",
        "payload": {"raw_output_bytes":80002}
    }));
    round_trip::<Command>(&json!({
        "type":"read_tool_content","thread":"example","seq":19,"request":8
    }));
    round_trip::<EngineEvent>(&json!({
        "type":"tool_content","thread":"example","seq":19,"request":8,
        "content":[{"type":"text","text":"full result"}],"raw_input":"full input"
    }));
    round_trip::<EngineEvent>(&json!({
        "type":"tool_content","thread":"example","seq":19,"request":8
    }));
}

#[test]
fn turn_context_and_incremental_tool_output_are_pinned() {
    round_trip::<ThreadEvent>(&json!({
        "type":"turn_context","working_directory":"/project","model":"reported"
    }));
    round_trip::<ThreadEvent>(&json!({"type":"turn_context"}));
    round_trip::<ThreadEvent>(&json!({
        "type":"proposed_plan_chunk","id":"plan","text":"Final step."
    }));
    round_trip::<ThreadEvent>(&json!({
        "type":"tool_call_update","id":"cmd","content":[
            {"type":"terminal_omitted","omitted_bytes":904},
            {"type":"terminal","output":"Final line.\n","exit_code":3}
        ]
    }));
}

#[test]
fn text_corrections_are_pinned() {
    for tag in ["message_corrected", "thought_corrected"] {
        round_trip::<ThreadEvent>(&json!({"type":tag,"id":"section","text":"Updated."}));
        round_trip::<ThreadEvent>(
            &json!({"type":tag,"id":"section","text":" More.","continued":true}),
        );
    }
    round_trip::<ThreadEvent>(&json!({"type":"thought_item","id":"section"}));
}

#[test]
fn native_text_items_and_corrections_use_the_same_tags_inside_the_timeline() {
    for item in [
        json!({"type":"message_item","id":"item"}),
        json!({"type":"message_corrected","id":"item","text":"new","continued":true}),
        json!({"type":"thought_item","id":"section"}),
        json!({"type":"thought_corrected","id":"section","text":""}),
        json!({"type":"proposed_plan_chunk","id":"plan","text":"step"}),
    ] {
        round_trip::<ThreadEvent>(
            &json!({"type":"native_subagent_entry","id":"child","item":item}),
        );
    }
}
