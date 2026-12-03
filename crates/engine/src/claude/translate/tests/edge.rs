use super::*;

#[test]
fn success_only_recovers_a_missing_literal_suffix() {
    for (result, expected) in [("One two", " two"), ("One", ""), ("Disagree", "")] {
        let mut translator = Translator::default();
        translator.translate(&json!({"type":"stream_event","event":{
            "type":"content_block_start","index":0,"content_block":{"type":"text","text":"One"}
        }}));
        let out =
            translator.translate(&json!({"type":"result","subtype":"success","result":result}));
        let trace = RecordedTurn {
            events: out.events,
            ..RecordedTurn::default()
        };
        assert_eq!(trace.text(), expected, "{result}");
    }
}

#[test]
fn terminal_http_failure_and_empty_success_are_distinct() {
    for status in [json!(500), json!(529), Value::Null] {
        let mut translator = Translator::default();
        translator.translate(&json!({"type":"system","subtype":"api_retry","attempt":2,
            "max_retries":10,"retry_delay_ms":1200,"error_status":529}));
        let result = translator.translate(&json!({"type":"result","subtype":"success",
            "is_error":false,"result":"","api_error_status":status,
        }));
        let Some(Action::End { reason, detail }) = result.action else {
            panic!("result did not end")
        };
        if status.is_null() {
            assert_eq!(reason, StopReason::Completed);
            assert!(detail.is_none());
        } else {
            assert_eq!(reason, StopReason::Failed);
            assert!(detail.unwrap().message().contains("Try again in a moment"));
        }
    }
}

#[test]
fn permission_without_tool_id_reuses_only_a_unique_matching_call() {
    let mut translator = Translator::default();
    for (tool_count, expected) in [(1, "first"), (2, "avcode-permission-p2")] {
        let id = if tool_count == 1 { "first" } else { "second" };
        translator.translate(&json!({"type":"assistant","message":{"content":[
            {"type":"tool_use","id":id,"name":"Read","input":{"file_path":"file.txt"}}
        ]}}));
        let out = translator.translate(&json!({"type":"control_request","request_id":format!("p{tool_count}"),
            "request":{"subtype":"can_use_tool","tool_name":"Read","input":{"file_path":"file.txt"}}
        }));
        assert!(matches!(out.action, Some(Action::Permission(p)) if p.tool_call.0 == expected));
    }
}

#[test]
fn model_reports_follow_root_requests_across_stream_and_envelope() {
    let mut translator = Translator::default();
    let frames = [
        json!({"type":"stream_event","event":{"type":"message_start","message":{"model":"root-a"}}}),
        json!({"type":"assistant","message":{"model":"root-a","content":[]}}),
        json!({"type":"assistant","parent_tool_use_id":"child","message":{"model":"child-model","content":[]}}),
        json!({"type":"assistant","message":{"model":"root-b","content":[]}}),
    ];
    let models: Vec<_> = frames
        .iter()
        .flat_map(|f| translator.translate(f).events)
        .filter_map(|event| match event {
            ThreadEvent::ThreadModelReported { model } => Some(model),
            _ => None,
        })
        .collect();
    assert_eq!(models, ["root-a", "root-b"]);
}

#[test]
fn native_tasks_can_arrive_before_tool_identity_and_duplicates_do_not_reopen_them() {
    let mut translator = Translator::default();
    let frames = [
        json!({"type":"system","subtype":"task_started","task_id":"early","tool_use_id":"agent"}),
        json!({"type":"system","subtype":"task_notification","task_id":"early","status":"completed"}),
        json!({"type":"assistant","message":{"content":[
            {"type":"tool_use","id":"agent","name":"Agent","input":{"description":"Review"}}
        ]}}),
        json!({"type":"system","subtype":"task_updated","task_id":"early","patch":{"status":"running"}}),
        json!({"type":"system","subtype":"task_notification","task_id":"early","status":"completed"}),
    ];
    let statuses: Vec<_> = frames
        .iter()
        .flat_map(|f| translator.translate(f).events)
        .filter_map(|event| match event {
            ThreadEvent::Subagent { id, status, .. } => {
                assert_eq!(id, "agent");
                Some(status)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        statuses,
        [
            SubagentStatus::Started,
            SubagentStatus::Running,
            SubagentStatus::Completed
        ]
    );
}

#[test]
fn the_background_registry_keeps_a_launch_running() {
    let mut translator = Translator::default();
    let frames = [
        json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"agent","name":"Agent","input":{}}]}}),
        json!({"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"task","task_type":"local_agent"}]}),
        json!({"type":"system","subtype":"task_started","task_id":"task","tool_use_id":"agent","task_type":"local_agent"}),
        json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"agent","content":"Started."}]}}),
        json!({"type":"system","subtype":"task_notification","task_id":"task","status":"completed"}),
    ];
    let statuses: Vec<_> = frames
        .iter()
        .map(|f| {
            translator
                .translate(f)
                .events
                .into_iter()
                .filter_map(|event| match event {
                    ThreadEvent::Subagent { status, .. } => Some(status),
                    _ => None,
                })
                .next_back()
        })
        .collect();
    assert_eq!(
        statuses,
        [
            Some(SubagentStatus::Started),
            None,
            Some(SubagentStatus::Running),
            None,
            Some(SubagentStatus::Completed)
        ]
    );
}

#[test]
fn usage_limit_reset_only_explains_a_terminal_limit_failure() {
    let candidates = [
        ("allowed_warning", Value::Null, Value::Null, false, false),
        ("rejected", json!("allowed"), Value::Null, false, false),
        ("rejected", Value::Null, json!(429), false, true),
        ("rejected", json!("allowed"), json!(429), false, false),
        ("rejected", Value::Null, Value::Null, true, true),
    ];
    for (status, overage, http, error, shows_reset) in candidates {
        let mut translator = Translator::default();
        translator.translate(&json!({"type":"rate_limit_event","rate_limit_info":{
            "status":status,"overageStatus":overage,"resetsAt":1792800000,
        }}));
        let result = translator.translate(&json!({"type":"result","subtype":"success",
            "is_error":error,"api_error_status":http,"result":"",
        }));
        let Some(Action::End { reason, detail }) = result.action else {
            panic!("result did not end")
        };
        assert_eq!(
            reason,
            if error || !http.is_null() {
                StopReason::UsageLimit
            } else {
                StopReason::Completed
            }
        );
        assert!(detail.is_none());
        let limits = result
            .events
            .iter()
            .find(|event| matches!(event, ThreadEvent::UsageLimits(_)));
        assert_eq!(
            limits.map(|limits| serde_json::to_value(limits).unwrap()),
            shows_reset.then(
                || json!({"type":"usage_limits","primary":{"reset_at_ms":1792800000000_u64}})
            )
        );
    }
}

#[test]
fn retry_reports_progress_without_failing_a_successful_result() {
    use super::super::result::ApiRetry;
    use avcode_events::ToolCallContent::Text;

    let mut translator = Translator::default();
    let out = translator.translate(&json!({"type":"system","subtype":"api_retry","attempt":2,
        "max_retries":10,"retry_delay_ms":1200,"error_status":503}));
    assert!(out.action.is_none());
    assert!(out.notices.contains(&Notice::ApiRetry(ApiRetry {
        attempt: 2,
        total: 10,
        delay: 1200,
        status: Some(503)
    })));
    let [ThreadEvent::ToolCall(call)] = out.events.as_slice() else {
        panic!("expected a new retry card");
    };
    assert_eq!(call.status, ToolStatus::InProgress);
    let next = translator.translate(&json!({"type":"system","subtype":"api_retry","attempt":3,
        "max_retries":10,"retry_delay_ms":2400,"error_status":429}));
    assert!(
        matches!(next.events.as_slice(), [ThreadEvent::ToolCallUpdate(update)]
        if update.id == call.id && matches!(update.content.as_deref(), Some([Text { text }])
            if text.contains("3 of 10") && text.contains("2400 ms")))
    );
    let success = translator.translate(&json!({"type":"result","subtype":"success"}));
    assert!(matches!(
        success.action,
        Some(Action::End {
            reason: StopReason::Completed,
            ..
        })
    ));
    assert!(
        matches!(success.events.as_slice(), [ThreadEvent::ToolCallUpdate(update)]
        if update.id == call.id && update.status == Some(ToolStatus::Completed))
    );
}

#[test]
fn an_unavailable_provider_settles_the_retry_card_with_safe_guidance() {
    for status in [503, 529] {
        let mut translator = Translator::default();
        translator.translate(&json!({"type":"system","subtype":"api_retry","attempt":2,
            "max_retries":10,"retry_delay_ms":100,"error_status":status}));
        let failed = translator.translate(&json!({"type":"result","subtype":"success",
            "is_error":true,"terminal_reason":"api_error"}));
        assert!(matches!(failed.action, Some(Action::End {
            reason: StopReason::Failed, detail: Some(detail)
        }) if detail.message().contains("Try again in a moment")));
        assert!(
            matches!(failed.events.as_slice(), [ThreadEvent::ToolCallUpdate(update)]
            if update.status == Some(ToolStatus::Failed))
        );
    }
}

#[test]
fn compaction_settles_once_on_a_boundary_or_turn_end() {
    let turn = replay(&mut Translator::default(), "compaction.ndjson");
    assert!(turn.text().is_empty());
    let calls = turn.calls();
    assert_eq!(calls.len(), 3);
    assert_eq!(
        calls.iter().map(|call| call.status).collect::<Vec<_>>(),
        [
            ToolStatus::Completed,
            ToolStatus::Completed,
            ToolStatus::Failed
        ]
    );
    for (call, counts) in calls.iter().zip(["500 to 50", "600 to 60"]) {
        assert!(
            serde_json::to_string(&call.content)
                .unwrap()
                .contains(counts)
        );
    }
    let log = serde_json::to_string(&turn.events).unwrap();
    assert!(!log.contains("Private compacted summary."));
    assert!(!log.contains("private failure detail"));
}

#[test]
fn tool_results_preserve_edits_references_and_terminal_details() {
    use avcode_events::ToolCallContent;

    let turn = replay(&mut Translator::default(), "tool-result-details.ndjson");
    let calls = turn.calls();
    let call = |id| calls.iter().find(|call| call.id.0 == id).unwrap();
    assert!(matches!(&call("write").content[0],
        ToolCallContent::Diff(Diff { old_text: None, new_text, .. }) if new_text == "New file"));
    let changes: Vec<_> = call("multi")
        .content
        .iter()
        .filter_map(|content| match content {
            ToolCallContent::Diff(diff) => Some((diff.old_text.as_deref(), diff.new_text.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(changes, [(Some("first"), "one"), (Some("second"), "two")]);
    assert!(
        serde_json::to_string(&call("notebook").content)
            .unwrap()
            .contains("print(1)")
    );
    let media = serde_json::to_string(call("media")).unwrap();
    for value in ["Attachment description.", "image/png", "Notes"] {
        assert!(media.contains(value), "{value}: {media}");
    }
    assert!(!media.contains("private-binary-sentinel"));
    let search = serde_json::to_string(&call("search").content).unwrap();
    for value in [
        "Available tools.",
        "mcp__calendar__list",
        "mcp__calendar__create",
    ] {
        assert!(search.contains(value), "{value}: {search}");
    }
}

#[test]
fn terminal_results_keep_the_reported_exit_code_with_the_output() {
    let turn = replay(&mut Translator::default(), "tool-result-details.ndjson");
    let calls = turn.calls();
    let call = calls.iter().find(|call| call.id.0 == "bash").unwrap();
    let terminal = serde_json::to_string(&call.content).unwrap();
    assert_eq!(terminal.matches("Partial output").count(), 1);
    assert!(terminal.contains("Command error"));
    assert!(terminal.contains("Exit code 1"));
    assert!(terminal.contains(r#""exit_code":1"#));
    assert_eq!(call.status, ToolStatus::Failed);
}

#[test]
fn server_search_pairs_streamed_call_with_result_and_keeps_the_answer() {
    let turn = replay(&mut Translator::default(), "hosted-search.ndjson");
    assert_eq!(turn.text(), "Rust search answer.");
    let calls = turn.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].status, ToolStatus::Completed);
    let output = serde_json::to_string(&calls[0]).unwrap();
    assert!(output.contains("https://www.rust-lang.org/"));
    assert!(!output.contains("opaque-private-data"));
}

#[test]
fn plans_replace_todos_and_update_tasks_in_place() {
    use avcode_events::PlanEntryStatus::{Completed, InProgress, Pending};

    let turn = replay(&mut Translator::default(), "plans.ndjson");
    let snapshots: Vec<Vec<_>> = turn
        .events
        .iter()
        .filter_map(|event| match event {
            ThreadEvent::Plan { entries } => Some(
                entries
                    .iter()
                    .map(|e| (e.content.as_str(), e.status))
                    .collect(),
            ),
            _ => None,
        })
        .collect();
    assert_eq!(
        snapshots,
        [
            vec![
                ("Inspect", Completed),
                ("Edit", InProgress),
                ("Verify", Pending)
            ],
            vec![
                ("Inspect", Completed),
                ("Edit", Completed),
                ("Verify", Pending)
            ],
            vec![("Write tests", Pending)],
            vec![("Write tests", Completed)],
        ]
    );
}

#[test]
fn synthetic_stream_text_does_not_enter_the_answer() {
    let mut translator = Translator::default();
    translator.translate(&json!({"type":"stream_event","event":{
        "type":"message_start","message":{"id":"synthetic","model":"<synthetic>"}
    }}));
    let out = translator.translate(&json!({"type":"stream_event","event":{
        "type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Private diagnostic"}
    }}));
    assert!(out.events.is_empty());
}

#[test]
fn a_refusal_retry_stops_only_the_unfinished_retracted_tools() {
    // Stream-json form from the Claude Agent SDK's fallback event schema.
    let mut translator = Translator::default();
    translator.translate(
        &json!({"type":"assistant","uuid":"old","message":{"id":"msg-old","content":[
            {"type":"text","text":"Prior answer"},
            {"type":"tool_use","id":"unfinished","name":"Read","input":{"file_path":"old"}},
            {"type":"tool_use","id":"finished","name":"Read","input":{"file_path":"other"}}
        ]}}),
    );
    translator.translate(&json!({"type":"user","message":{"content":[
        {"type":"tool_result","tool_use_id":"finished","content":"kept"}
    ]}}));
    let retry = json!({"type":"system","subtype":"model_refusal_fallback","retracted_message_uuids":["old"]});
    let events = serde_json::to_value(translator.translate(&retry).events).unwrap();
    assert!(events.as_array().unwrap().iter().any(|event| {
        event["type"] == "model_refusal_retried" && event["retracted"] == json!(["7:msg-old:0"])
    }));
    assert!(events.as_array().unwrap().iter().any(|event| {
        event["type"] == "tool_call_update"
            && event["id"] == "unfinished"
            && event["status"] == "stopped"
    }));
    assert!(
        !events
            .as_array()
            .unwrap()
            .iter()
            .any(|event| event["id"] == "finished")
    );
    assert!(translator.translate(&retry).events.is_empty());
    let retry_answer = translator.translate(&json!({
        "type":"assistant","uuid":"replacement","message":{"id":"msg-new","content":[
            {"type":"text","text":"Retry answer"}
        ]}
    }));
    assert!(retry_answer.events.contains(&ThreadEvent::MessageChunk {
        text: "Retry answer".into()
    }));
    let done =
        translator.translate(&json!({"type":"result","subtype":"success","result":"Retry answer"}));
    assert!(matches!(
        done.action,
        Some(Action::End {
            reason: StopReason::Completed,
            ..
        })
    ));
}

#[test]
fn authoritative_snapshots_replace_the_same_answer_and_reasoning_blocks() {
    for (kind, field, item_tag, correction_tag) in [
        ("text", "text", "message_item", "message_corrected"),
        ("thinking", "thinking", "thought_item", "thought_corrected"),
    ] {
        for final_text in ["Keep bar", "Keep", ""] {
            let mut translator = Translator::default();
            translator.translate(&json!({"type":"stream_event","event":{
                "type":"message_start","message":{"id":"original"}
            }}));
            let streamed = translator.translate(&json!({"type":"stream_event","event":{
                "type":"content_block_start","index":5,"content_block":{"type":kind,(field):"Keep foo"}
            }}));
            let tool = translator.translate(&json!({"type":"stream_event","event":{
                "type":"content_block_start","index":6,"content_block":{
                    "type":"tool_use","id":"read","name":"Read","input":{"file_path":"test"}
                }
            }}));
            assert!(
                tool.events
                    .iter()
                    .any(|event| matches!(event, ThreadEvent::ToolCall(_)))
            );
            let snapshot = translator.translate(&json!({"type":"assistant","message":{
                "id":"original","content":[{"type":kind,(field):final_text}]
            }}));
            let streamed = serde_json::to_value(streamed.events).unwrap();
            let snapshot = serde_json::to_value(snapshot.events).unwrap();
            let identity = streamed
                .as_array()
                .unwrap()
                .iter()
                .find(|event| event["type"] == item_tag)
                .unwrap();
            let correction = snapshot
                .as_array()
                .unwrap()
                .iter()
                .find(|event| event["type"] == correction_tag)
                .unwrap();
            assert_eq!(correction["id"], identity["id"]);
            assert_eq!(correction["text"], final_text);
        }
    }
}

#[test]
fn successful_result_can_extend_the_corrected_answer() {
    let mut translator = Translator::default();
    for frame in [
        json!({"type":"stream_event","event":{"type":"message_start","message":{"id":"answer"}}}),
        json!({"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":"Old answer"}}}),
        json!({"type":"assistant","message":{"id":"answer","content":[{"type":"text","text":"New answer"}]}}),
    ] {
        translator.translate(&frame);
    }
    let output = translator
        .translate(&json!({"type":"result","subtype":"success","result":"New answer. And more."}));
    assert!(output.events.contains(&ThreadEvent::MessageChunk {
        text: ". And more.".into()
    }));
}

#[test]
fn an_authoritative_envelope_corrects_compatible_positions_before_cross_matching() {
    // Schema-built partial and final assistant frames for the same message.
    let mut translator = Translator::default();
    let mut ids = Vec::new();
    let tool = json!({"type":"tool_use","id":"read","name":"Read","input":{"file_path":"test"}});
    for event in [
        json!({"type":"message_start","message":{"id":"positioned"}}),
        json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":"alpha"}}),
        json!({"type":"content_block_start","index":1,"content_block":tool}),
        json!({"type":"content_block_start","index":2,"content_block":{"type":"text","text":"beta"}}),
    ] {
        for event in translator
            .translate(&json!({"type":"stream_event","event":event}))
            .events
        {
            if let ThreadEvent::MessageItem { id } = event {
                ids.push(id);
            }
        }
    }
    let snapshot = translator.translate(&json!({"type":"assistant","message":{
        "id":"positioned","content":[{"type":"text","text":"beta"},tool,{"type":"text","text":"gamma"}]
    }}));
    let answers: Vec<_> = snapshot
        .events
        .into_iter()
        .filter(|event| {
            matches!(
                event,
                ThreadEvent::MessageItem { .. } | ThreadEvent::MessageCorrected { .. }
            )
        })
        .collect();
    assert_eq!(
        answers,
        [
            ThreadEvent::MessageCorrected {
                id: ids[0].clone(),
                text: "beta".into(),
                continued: false
            },
            ThreadEvent::MessageCorrected {
                id: ids[1].clone(),
                text: "gamma".into(),
                continued: false
            },
        ]
    );
}
