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
            assert!(detail.unwrap().contains("Try again in a moment"));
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
                StopReason::Failed
            } else {
                StopReason::Completed
            }
        );
        assert_eq!(
            detail.is_some_and(|detail| detail.contains("1792800000")),
            shows_reset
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
        }) if detail.contains("Try again in a moment")));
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
