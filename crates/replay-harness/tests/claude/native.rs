use avcode_events::{NativeSubagentItem, SubagentStatus};

use super::*;

#[tokio::test]
async fn late_background_activity_is_saved_while_the_thread_is_idle() {
    let (parent, late) = split_session(
        "background-after-turn.ndjson",
        r#""user_message_uuid""#,
        true,
    );
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        parent,
        json!({"wait_file":"release-native"}),
        late,
        offer("Next turn", "second"),
        started("second"),
        emit("follow-up.ndjson"),
    ])
    .await;
    replay.prompt(PROMPT);
    let first = replay.until_end().await;
    assert!(first.iter().any(|event| matches!(event,
        ThreadEvent::Subagent { id, status: SubagentStatus::Running, .. }
        if id == "agent-old"
    )));
    assert_eq!(end(&first, StopReason::Completed), None);
    std::fs::write(replay.directory.path().join("release-native"), "").unwrap();
    assert!(matches!(replay.event().await,
        ThreadEvent::NativeSubagentEntry {
            id, owning_turn_start: Some(Seq(2)),
            item: NativeSubagentItem::MessageItem { .. }
        } if id == "agent-old"));
    assert!(matches!(replay.event().await,
        ThreadEvent::NativeSubagentEntry {
            id, owning_turn_start: Some(Seq(2)),
            item: NativeSubagentItem::MessageChunk { text }
        } if id == "agent-old" && text == "Late answer."));
    assert!(matches!(replay.event().await, ThreadEvent::Subagent {
        id, status: SubagentStatus::Completed, ..
    } if id == "agent-old"));

    replay.prompt("Next turn");
    let second = replay.until_end().await;
    let statuses: Vec<_> = second
        .iter()
        .filter_map(|event| match event {
            ThreadEvent::Subagent { id, status, .. } => Some((id.as_str(), *status)),
            _ => None,
        })
        .collect();
    assert!(statuses.is_empty());
    assert_eq!(text(&second), "Same harness session.");
    assert_eq!(end(&second, StopReason::Completed), None);
}

#[tokio::test]
async fn native_permission_keeps_the_child_tool_and_original_control_request() {
    let (before, after) = split_session("native-timelines.ndjson", "\"request_id\":\"perm\"", true);
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        before,
        json!({"expect":{"type":"control_response","response":{
            "subtype":"success","request_id":"perm","response":{
                "behavior":"allow","updatedInput":{"file_path":"tests.rs"}
            }
        }}}),
        after,
    ])
    .await;
    let mut tool_announced = false;
    replay.prompt(PROMPT);
    loop {
        match replay.event().await {
            ThreadEvent::NativeSubagentEntry {
                id,
                item: NativeSubagentItem::ToolCall(call),
                ..
            } if id == "alpha" && call.id.0 == "child-tool" => tool_announced = true,
            ThreadEvent::PermissionRequest {
                id,
                tool_call,
                options,
                subagent,
                ..
            } => {
                assert!(tool_announced);
                assert_eq!(tool_call.0, "child-tool");
                assert_eq!(subagent.as_deref(), Some("alpha"));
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
            ThreadEvent::TurnEnd {
                reason,
                failure,
                detail,
                ..
            } => {
                panic!(
                    "turn ended before child permission: {reason:?}, failure {failure:?}, detail {detail:?}"
                )
            }
            _ => {}
        }
    }
    let events = replay.until_end().await;
    assert!(events.iter().any(|event| matches!(event,
        ThreadEvent::NativeSubagentEntry { id, item: NativeSubagentItem::ToolCallUpdate(update), .. }
        if id == "alpha" && update.id.0 == "child-tool" && update.status == Some(ToolStatus::Completed))));
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn child_result_does_not_close_routing_and_interrupt_keeps_child_activity() {
    let (before, after) = split_session("native-cancelled.ndjson", "control_response", false);
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        before,
        interrupt(),
        after,
    ])
    .await;
    replay.prompt(PROMPT);
    loop {
        match replay.event().await {
            ThreadEvent::NativeSubagentEntry {
                id,
                item: NativeSubagentItem::MessageChunk { text },
                ..
            } => {
                assert_eq!(id, "agent-tool");
                assert_eq!(text, "Before interrupt.");
                break;
            }
            ThreadEvent::TurnEnd { reason, .. } => {
                panic!("child ended the parent turn: {reason:?}")
            }
            _ => {}
        }
    }
    replay.cancel();
    let events = replay.until_end().await;
    assert!(
        events.iter().any(|event| matches!(event,
        ThreadEvent::Subagent { id, status: SubagentStatus::Cancelled, .. } if id == "agent-tool"))
    );
    assert_eq!(end(&events, StopReason::Cancelled), None);
}
