use super::*;

fn assistant(text: &str) -> Value {
    json!({"type":"assistant","uuid":"answer-envelope","message":{
        "id":"answer-item","content":[{"type":"text","text":text}]
    }})
}

#[tokio::test]
async fn result_only_ownership_retains_the_answer() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        frame(&assistant("Early answer.")),
        frame(&json!({"type":"result","subtype":"success","user_message_uuid":"{{prompt}}"})),
    ])
    .await;
    replay.prompt(PROMPT);
    let log = replay.until_end().await;
    assert_eq!(end(&log, StopReason::Completed), None);
    assert_eq!(text(&log), "Early answer.");
}

#[tokio::test]
async fn untagged_result_without_start_ends_as_uncertain() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        frame(&assistant("Unknown owner.")),
        modes::success(),
        json!({"wait_file":"hold"}),
    ])
    .await;
    replay.prompt(PROMPT);
    let log = replay.until_end().await;
    assert!(
        end(&log, StopReason::Failed)
            .unwrap()
            .contains("could not confirm")
    );
    assert_eq!(text(&log), "");
}

#[tokio::test]
async fn malformed_parent_gets_a_control_reply() {
    let mut replay = Replay::start(&[
        message(PROMPT), started("prompt"),
        frame(&json!({"type":"control_request","request_id":"invalid-parent","parent_tool_use_id":false,
            "request":{"subtype":"can_use_tool","tool_name":"Read","input":{"file_path":"example"}}
        })),
        json!({"expect":{"type":"control_response","response":{"request_id":"invalid-parent","subtype":"error","error":"avcode does not support this control request."}}}),
        modes::success(),
    ]).await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn terminal_failures_override_a_success_wrapper() {
    for (terminal, reason) in [
        ("prompt_too_long", StopReason::ContextWindowExceeded),
        ("malformed_tool_use_exhausted", StopReason::Failed),
        ("tool_deferred_unavailable", StopReason::Failed),
        ("unknown_future_failure", StopReason::Failed),
    ] {
        let mut replay = Replay::start(&[
            message(PROMPT), started("prompt"),
            frame(&json!({"type":"result","subtype":"success","is_error":false,"terminal_reason":terminal,
                "result":"Do not recover this as an answer."})),
        ]).await;
        replay.prompt(PROMPT);
        let log = replay.until_end().await;
        end(&log, reason);
        assert!(text(&log).is_empty(), "{terminal}");
    }
}

#[tokio::test]
async fn access_denied_does_not_infer_sign_out_from_the_assistant_label() {
    let mut replay = Replay::start(&[
        message(PROMPT), started("prompt"),
        frame(&json!({"type":"assistant","error":"authentication_failed","message":{"model":"<synthetic>"}})),
        frame(&json!({"type":"result","subtype":"success","api_error_status":403,"is_error":true})),
    ]).await;
    replay.prompt(PROMPT);
    assert!(
        end(&replay.until_end().await, StopReason::Failed)
            .unwrap()
            .contains("refused access")
    );
}

#[tokio::test]
async fn compaction_can_complete_without_a_boundary_packet() {
    let mut replay = Replay::start(&[
        message("/compact"),
        started("prompt"),
        frame(&json!({"type":"system","subtype":"status","status":"compacting"})),
        frame(
            &json!({"type":"system","subtype":"status","status":null,"compact_result":"success"}),
        ),
        modes::success(),
    ])
    .await;
    replay.prompt("/compact");
    let log = replay.until_end().await;
    assert!(
        log.iter()
            .any(|event| matches!(event, ThreadEvent::ToolCallUpdate(update)
        if update.status == Some(ToolStatus::Completed)))
    );
}

#[tokio::test]
async fn consolidated_hosted_fetch_error_settles_its_call() {
    let mut replay = Replay::start(&[
        message(PROMPT), started("prompt"),
        frame(&json!({"type":"assistant","message":{"id":"hosted","content":[
            {"type":"server_tool_use","id":"fetch","name":"web_fetch","input":{}},
            {"type":"web_fetch_tool_result","tool_use_id":"fetch","content":{"type":"web_fetch_tool_result_error","error_code":"invalid_url"}}
        ]}})),
        modes::success(),
    ]).await;
    replay.prompt(PROMPT);
    assert!(
        replay
            .until_end()
            .await
            .iter()
            .any(|event| matches!(event, ThreadEvent::ToolCallUpdate(update)
        if update.id.0 == "fetch" && update.status == Some(ToolStatus::Failed)))
    );
}

#[tokio::test]
async fn native_permission_denial_preserves_the_reasons_and_status() {
    let mut replay = Replay::start(&[
        message(PROMPT), started("prompt"),
        frame(&json!({"type":"assistant","message":{"id":"test","content":[{"type":"tool_use","id":"read","name":"Read","input":{"file_path":"example"}}]}})),
        frame(&json!({"type":"system","subtype":"permission_denied","tool_use_id":"read","tool_name":"Read","reason":"Blocked by policy"})),
        frame(&json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"read","is_error":true,"content":"Permission denied."}]}})),
        modes::success(),
    ]).await;
    replay.prompt(PROMPT);
    let log = replay.until_end().await;
    assert!(format!("{log:?}").contains("Blocked by policy"));
    assert!(
        log.iter()
            .any(|event| matches!(event, ThreadEvent::ToolCallUpdate(update)
        if update.id.0 == "read" && update.status == Some(ToolStatus::Declined)))
    );
    assert!(
        !log.iter()
            .any(|event| matches!(event, ThreadEvent::ToolCallUpdate(update)
        if update.id.0 == "read" && update.status == Some(ToolStatus::Failed)))
    );
}

#[tokio::test]
async fn replacement_withdraws_previous_answer_by_envelope_id() {
    let mut replay = Replay::start(&[
        message(PROMPT), started("prompt"),
        frame(&assistant("Withdraw this.")),
        frame(&json!({"type":"assistant","uuid":"replacement","supersedes":["answer-envelope"],"message":{
            "id":"replacement-item","content":[{"type":"text","text":"Use this answer."}]
        }})),
        modes::success(),
    ]).await;
    replay.prompt(PROMPT);
    let log = replay.until_end().await;
    assert!(format!("{log:?}").contains("Retract"));
}

#[tokio::test]
async fn a_startup_settings_warning_prevents_the_first_prompt() {
    let mut replay = Replay::start(&[]).await;
    let mut startup = plan_with_handshake(&[json!({"wait_file":"hold"})], None);
    startup["steps"].as_array_mut().unwrap().insert(
        1,
        frame(&json!({
            "type":"system","subtype":"informational","level":"warning",
            "tag":"settings_not_in_effect","session_id":"{{session}}",
            "content":"Ignored sandbox settings; do not save raw text."
        })),
    );
    std::fs::write(
        replay.directory.path().join("replay.json"),
        startup.to_string(),
    )
    .unwrap();
    replay.prompt(PROMPT);
    let log = replay.until_end().await;
    assert!(end(&log, StopReason::Failed).unwrap().contains("sandbox"));
    assert!(format!("{log:?}").contains("SettingsNotApplied"));
    assert!(!format!("{log:?}").contains("do not save raw text"));
}

#[tokio::test]
async fn clear_and_session_write_loss_are_visible_separately() {
    let mut replay = Replay::start(&[
        message("/clear"),
        started("prompt"),
        frame(
            &json!({"type":"conversation_reset","new_conversation_id":"new-context",
                "session_id":"{{session}}","user_message_uuid":"{{prompt}}"
            }),
        ),
        frame(
            &json!({"type":"system","subtype":"session_writes_lost","error_code":"ENOSPC",
                "lost":["transcript"],"session_id":"{{session}}"
            }),
        ),
        modes::success(),
    ])
    .await;
    replay.prompt("/clear");
    let log = replay.until_end().await;
    let output = format!("{log:?}");
    assert!(output.contains("HarnessConversationCleared"));
    assert!(output.contains("could not save its transcript"));
}

#[tokio::test]
async fn background_shell_stays_open_until_its_task_finishes() {
    let mut replay = Replay::start(&[
        message(PROMPT), started("prompt"),
        frame(&json!({"type":"assistant","message":{"id":"launch","content":[{"type":"tool_use","id":"shell","name":"Bash","input":{"command":"printf done","run_in_background":true}}]}})),
        frame(&json!({"type":"system","subtype":"task_started","task_type":"local_bash",
            "task_id":"shell-task","tool_use_id":"shell","is_backgrounded":false})),
        frame(&json!({"type":"system","subtype":"task_updated","task_id":"shell-task",
            "patch":{"is_backgrounded":true}})),
        frame(&json!({"type":"user","message":{"content":[
            {"type":"tool_result","tool_use_id":"shell","content":"Running in background."}
        ]}})),
        modes::success(),
        json!({"wait_file":"background-exit"}),
        frame(&json!({"type":"system","subtype":"task_notification","task_id":"shell-task","tool_use_id":"shell","status":"failed"})),
    ]).await;
    replay.prompt(PROMPT);
    assert!(
        replay
            .until_end()
            .await
            .iter()
            .any(|event| matches!(event, ThreadEvent::ToolCallUpdate(update)
        if update.id.0 == "shell" && update.status == Some(ToolStatus::Background)))
    );
    std::fs::write(replay.directory.path().join("background-exit"), []).unwrap();
    assert!(
        matches!(replay.event().await, ThreadEvent::ToolCallUpdate(update)
        if update.id.0 == "shell" && update.status == Some(ToolStatus::Failed))
    );
}

#[tokio::test]
async fn task_continuation_appears_separately_from_the_answer() {
    let mut replay = Replay::start(&[
        message(PROMPT), started("prompt"),
        frame(&json!({"type":"assistant","message":{"id":"monitor-launch","content":[{"type":"tool_use","id":"monitor","name":"Monitor","input":{}}]}})),
        frame(&json!({"type":"system","subtype":"task_started","task_type":"monitor",
            "session_id":"{{session}}","task_id":"monitor-task","tool_use_id":"monitor","is_backgrounded":true})),
        modes::success(),
        json!({"wait_file":"monitor-wake"}),
        frame(&json!({"type":"system","subtype":"task_notification","session_id":"{{session}}",
            "task_id":"monitor-task","tool_use_id":"monitor","status":"completed"})),
        frame(&assistant("Monitor answer.")),
        frame(&json!({"type":"result","subtype":"success","session_id":"{{session}}",
            "origin":{"kind":"task-notification"},"result":"Monitor answer."
        })),
    ]).await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    std::fs::write(replay.directory.path().join("monitor-wake"), []).unwrap();
    loop {
        let event = replay.event().await;
        assert!(!matches!(event, ThreadEvent::MessageChunk { .. }));
        if format!("{event:?}").contains("Monitor answer.") {
            break;
        }
    }
}

#[tokio::test]
async fn a_failed_compact_command_keeps_its_owned_reason() {
    let mut replay = Replay::start(&[
        message("/compact"),
        started("prompt"),
        frame(&json!({"type":"system","subtype":"status","status":"compacting"})),
        frame(&json!({"type":"system","subtype":"status","status":null,"compact_result":"failed",
            "compact_error":"The context could not be reduced."
        })),
        frame(&json!({"type":"result","subtype":"success","is_error":false,"local_command":"compact"})),
    ]).await;
    replay.prompt("/compact");
    let log = replay.until_end().await;
    assert_eq!(
        end(&log, StopReason::Failed),
        Some("The context could not be reduced.")
    );
    assert!(
        log.iter()
            .any(|event| matches!(event, ThreadEvent::ToolCallUpdate(update)
        if update.status == Some(ToolStatus::Failed)))
    );
}

#[tokio::test]
async fn exit_plan_mode_reviews_the_whole_plan_and_echoes_only_its_input() {
    use avcode_events::{PermissionDescription, PermissionTarget};

    let input = json!({
        "plan":"# Plan\n1. Check notes.\n2. Preserve the final newline.\n",
        "planFilePath":"/prepared/plan.md",
        "allowedPrompts":[{"tool":"Bash","prompt":"run the checks"}]
    });
    let mut replay = Replay::start(&[
        message(PROMPT), started("prompt"),
        frame(&json!({"type":"control_request","request_id":"plan","request":{
            "subtype":"can_use_tool","tool_use_id":"plan-call","tool_name":"ExitPlanMode",
            "input":input,"future":{"hint":"Review this plan"},"unused":null
        }})),
        json!({"expect":{"type":"control_response","response":{
            "subtype":"success","request_id":"plan","response":{"behavior":"allow","updatedInput":input}
        }}}),
        modes::success(),
    ]).await;
    replay.prompt(PROMPT);
    let mut raw_input = None;
    loop {
        match replay.event().await {
            ThreadEvent::ToolCall(call) if call.id.0 == "plan-call" => raw_input = call.raw_input,
            ThreadEvent::PermissionRequest {
                id,
                target,
                options,
                ..
            } => {
                let Some(PermissionTarget::Review {
                    description: PermissionDescription::Described { tool },
                    scope: Some(scope),
                    ..
                }) = target
                else {
                    panic!("the plan requires a complete review");
                };
                assert_eq!(tool, "ExitPlanMode");
                assert_eq!(
                    serde_json::from_str::<Value>(&raw_input.unwrap()).unwrap(),
                    input
                );
                assert!(scope.contains(r#"{"future":{"hint":"Review this plan"}}"#));
                let choice = options
                    .into_iter()
                    .find(|option| option.kind == PermissionOptionKind::AllowOnce)
                    .unwrap();
                replay
                    .engine
                    .answer_fixture_permission(Command::AnswerPermission {
                        reviewed_through: None,
                        thread: replay.thread.clone(),
                        request: None,
                        id,
                        outcome: PermissionOutcome::Selected { option: choice.id },
                    })
                    .unwrap();
                break;
            }
            ThreadEvent::TurnEnd { .. } => panic!("expected a request to approve the plan"),
            _ => {}
        }
    }
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}
