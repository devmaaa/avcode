use avcode_events::{NativeSubagentItem, PermissionOptionKind, PermissionOutcome, SubagentStatus};

use super::*;

#[tokio::test]
async fn native_updates_can_arrive_after_the_parent_prompt_reply() {
    let mut replay = Replay::start(|dir| {
        turn(
            dir,
            &[
                recording("native-late-start"),
                completed(4),
                json!({"wait_file":"release-native"}),
                recording("native-late-output"),
                json!({"exit":0}),
            ],
        )
    })
    .await;
    replay.prompt(PROMPT);
    let first = replay.until_end().await;
    assert_eq!(end(&first, StopReason::Completed), None);
    std::fs::write(replay.directory.path().join("release-native"), "").unwrap();
    assert!(
        matches!(replay.event().await, ThreadEvent::NativeSubagentEntry {
        id, owning_turn_start: Some(Seq(2)),
        item: NativeSubagentItem::MessageChunk { text },
    } if id == "late-child" && text == "Late ACP answer.")
    );
    assert!(
        matches!(replay.event().await, ThreadEvent::NativeTimelineGap {
        id, reason: avcode_events::NativeTimelineGapReason::DriverDisconnected,
    } if id == "late-child")
    );
}
#[tokio::test]
async fn child_permission_is_answered_in_the_owning_thread() {
    let (before, after) = recording_through_permission();
    let mut replay = Replay::start(|dir| {
        turn(
            dir,
            &[
                before,
                json!({"expect":{"jsonrpc":"2.0","id":"child-permission",
            "result":{"outcome":{"outcome":"selected","optionId":"yes"}}}}),
                after,
            ],
        )
    })
    .await;
    replay.prompt(PROMPT);
    let mut events = Vec::new();
    loop {
        match replay.event().await {
            ThreadEvent::PermissionRequest {
                id,
                options,
                subagent,
                tool_call,
                ..
            } => {
                assert_eq!(subagent.as_deref(), Some("alpha"));
                assert_eq!(tool_call.0, "read");
                let option = options
                    .into_iter()
                    .find(|option| option.kind == PermissionOptionKind::AllowOnce)
                    .unwrap()
                    .id;
                let _ = replay
                    .engine
                    .answer_fixture_permission(Command::AnswerPermission {
                        reviewed_through: None,
                        request: None,
                        thread: replay.thread.clone(),
                        id,
                        outcome: PermissionOutcome::Selected { option },
                    });
                break;
            }
            ThreadEvent::TurnEnd { reason, .. } => {
                panic!("turn ended before child permission: {reason:?}")
            }
            event => events.push(event),
        }
    }
    events.extend(replay.until_end().await);
    assert!(events.iter().any(|event| matches!(event,
        ThreadEvent::MessageChunk { text } if text == "Parent answer.")));
    assert!(!events.iter().any(|event| matches!(event,
        ThreadEvent::NativeSubagentEntry { id, item: NativeSubagentItem::MessageChunk { text }, .. }
        if id == "partial" && text == "Unannounced output.")));
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, ThreadEvent::Subagent { id, .. } if id == "hidden"))
    );
    assert!(events.iter().any(|event| matches!(event,
        ThreadEvent::Subagent { id, status: SubagentStatus::Cancelled, .. } if id == "nested")));
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn foreign_updates_and_permissions_are_ignored_after_a_native_child_is_announced() {
    let mut replay = Replay::start(|dir| turn(dir, &[
        update(&json!({"sessionUpdate":"subagent_update","sessionId":"owned"})),
        stdout(&json!({"jsonrpc":"2.0","method":"session/update","params":{
            "sessionId":"unrelated","update":{"sessionUpdate":"agent_message_chunk","content":{
                "type":"text","text":"Foreign reply."
            }}
        }})),
        stdout(&json!({"jsonrpc":"2.0","method":"session/update","params":{
            "sessionId":"unrelated","update":{"sessionUpdate":"current_mode_update","currentModeId":"auto"}
        }})),
        stdout(&json!({"jsonrpc":"2.0","id":"foreign","method":"session/request_permission","params":{
            "sessionId":"unrelated","toolCall":{"toolCallId":"read","kind":"read","title":"Read"},
            "options":[{"optionId":"yes","kind":"allow_once","name":"Allow"}]
        }})),
        json!({"expect":{"jsonrpc":"2.0","id":"foreign","result":{"outcome":{"outcome":"cancelled"}}}}),
        message("Parent reply."), completed(4),
    ])).await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(end(&events, StopReason::Completed), None);
    assert_eq!(text(&events), "Parent reply.");
    assert!(!events.iter().any(|event| matches!(
        event,
        ThreadEvent::PermissionRequest { .. } | ThreadEvent::PermissionModeChanged { .. }
    )));
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, ThreadEvent::Subagent { id, .. } if id == "unrelated"))
    );
}

#[tokio::test]
async fn a_childs_cancellation_withdraws_its_request_and_keeps_the_parent_running() {
    let (before, _) = recording_through_permission();
    let mut replay = Replay::start(|dir| {
        turn(
            dir,
            &[
                before,
                update(&json!({
                    "sessionUpdate":"subagent_update", "sessionId":"alpha",
                    "state":{"state":"idle", "stopReason":"cancelled"}
                })),
                json!({"expect":{"jsonrpc":"2.0","id":"child-permission",
                "result":{"outcome":{"outcome":"cancelled"}}}}),
                message("The parent continued."),
                completed(4),
            ],
        )
    })
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    let permission = events
        .iter()
        .find_map(|event| match event {
            ThreadEvent::PermissionRequest {
                id,
                subagent: Some(child),
                ..
            } if child == "alpha" => Some(id),
            _ => None,
        })
        .expect("the child's permission request");
    assert!(events.iter().any(|event| matches!(event,
        ThreadEvent::PermissionResolved { id, outcome: PermissionOutcome::Cancelled, .. }
        if id == permission)));
    assert!(events.iter().any(|event| matches!(event,
        ThreadEvent::MessageChunk { text } if text == "The parent continued.")));
    assert_eq!(end(&events, StopReason::Completed), None);
}

fn recording_through_permission() -> (Value, Value) {
    let recording =
        include_str!("../../../engine/tests/recorded-sessions/acp/native-timelines.ndjson");
    let lines: Vec<_> = recording
        .lines()
        .filter(|line| !line.starts_with('#'))
        .collect();
    let split = lines
        .iter()
        .position(|line| line.contains("\"id\":\"child-permission\""))
        .unwrap()
        + 1;
    (
        json!({"stdout":format!("{}\n", lines[..split].join("\n"))}),
        json!({"stdout":format!("{}\n", lines[split..].join("\n"))}),
    )
}

#[tokio::test]
async fn gap_late_root_activity_and_permission_are_saved_without_opening_a_turn() {
    let mut replay = Replay::start(|dir| {
        turn(
            dir,
            &[
                completed(4),
                json!({"wait_file":"release-late"}),
                message("A child reported back."),
                recording("permission-allow"),
                json!({"expect":{"jsonrpc":"2.0","id":"permission-1",
            "result":{"outcome":{"outcome":"selected","optionId":"no"}}}}),
                message("The detached tool was refused."),
            ],
        )
    })
    .await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    std::fs::write(replay.directory.path().join("release-late"), "").unwrap();
    assert_eq!(
        replay.event().await,
        ThreadEvent::MessageChunk {
            text: "A child reported back.".into()
        }
    );
    let id = loop {
        if let ThreadEvent::PermissionRequest { id, .. } = replay.event().await {
            break id;
        }
    };
    replay
        .engine
        .answer_fixture_permission(Command::AnswerPermission {
            thread: replay.thread.clone(),
            request: None,
            id,
            reviewed_through: None,
            outcome: PermissionOutcome::Selected {
                option: avcode_events::PermissionOptionId::new("no"),
            },
        })
        .unwrap();
    assert!(matches!(
        replay.event().await,
        ThreadEvent::PermissionResolved { .. }
    ));
    assert_eq!(
        replay.event().await,
        ThreadEvent::MessageChunk {
            text: "The detached tool was refused.".into()
        }
    );
}

#[tokio::test]
async fn stop_while_idle_cancels_the_root_session_without_opening_a_turn() {
    let mut replay = Replay::start(|dir| turn(dir, &[
        completed(4),
        json!({"wait_file":"release-background-command"}),
        update(&json!({"sessionUpdate":"tool_call","toolCallId":"background","kind":"execute",
            "title":"Command","status":"in_progress"})),
        json!({"expect":{"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":SESSION}}}),
    ])).await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    std::fs::write(
        replay.directory.path().join("release-background-command"),
        "",
    )
    .unwrap();
    assert!(matches!(replay.event().await, ThreadEvent::ToolCall(call)
        if call.status == avcode_events::ToolStatus::Background));
    replay.cancel();
    assert!(
        matches!(replay.event().await, ThreadEvent::ToolCallUpdate(update)
        if update.status == Some(avcode_events::ToolStatus::Unresolved))
    );
    assert!(matches!(
        replay.event().await,
        ThreadEvent::EngineNotice { .. }
    ));
}
