use avcode_events::{NativeSubagentItem, SubagentStatus};

use super::*;

#[tokio::test]
async fn late_child_output_remains_in_its_owning_turn_after_parent_completion() {
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        json!({"emit":session_path("native-late-start.ndjson")}),
        json!({"wait_file":"release-native"}),
        json!({"emit":session_path("native-late-output.ndjson")}),
        // Schema-built completed item for the child whose delta was recorded.
        json!({"stdout": format!("{}\n", json!({
            "method":"item/completed","params":{
                "threadId":"late-child","turnId":"child-turn",
                "item":{"type":"agentMessage","id":"answer","text":"Corrected late answer."}
            }
        }))}),
    ])
    .await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    std::fs::write(replay.directory.path().join("release-native"), "").unwrap();
    loop {
        match replay.event().await {
            ThreadEvent::NativeSubagentEntry {
                id,
                owning_turn_start,
                item: NativeSubagentItem::MessageChunk { text },
            } => {
                assert_eq!(id, "late-child");
                assert_eq!(owning_turn_start, Some(Seq(2)));
                assert_eq!(text, "Late Codex answer.");
                break;
            }
            ThreadEvent::NativeSubagentEntry {
                id,
                owning_turn_start,
                item: NativeSubagentItem::MessageItem { id: item },
            } => {
                assert_eq!(id, "late-child");
                assert_eq!(owning_turn_start, Some(Seq(2)));
                assert_eq!(item, "answer");
            }
            event => assert!(matches!(event, ThreadEvent::Subagent { .. }), "{event:?}"),
        }
    }
    assert!(
        matches!(replay.event().await, ThreadEvent::NativeSubagentEntry {
        id,
        owning_turn_start: Some(Seq(2)),
        item: NativeSubagentItem::MessageCorrected { id: item, text, continued: false },
    } if id == "late-child" && item == "answer" && text == "Corrected late answer.")
    );
}

#[tokio::test]
async fn turn_start_retains_early_child_frames_and_parent_answers_child_approval() {
    let (early, rest) = split("native-timelines.ndjson", "\"id\":31", true);
    let (early, active) = split_stdout(&early, "\"delta\":\"Child \"");
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        early,
        turn_reply(3, "turn-1"),
        active,
        json!({"expect":{"id":31,"result":{"decision":"accept"}}}),
        rest,
    ])
    .await;
    replay.prompt(PROMPT);
    let mut before = Vec::new();
    loop {
        let event = replay.event().await;
        match event {
            ThreadEvent::PermissionRequest {
                id,
                subagent,
                options,
                ..
            } => {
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
            ThreadEvent::TurnEnd { reason, .. } => {
                panic!("turn ended before child permission: {reason:?}")
            }
            event => before.push(event),
        }
    }
    before.extend(replay.until_end().await);
    assert_eq!(text(&before), "Parent answer.");
    assert!(before.iter().any(|event| matches!(event,
        ThreadEvent::NativeSubagentEntry { id, item: NativeSubagentItem::MessageChunk { text }, .. }
        if id == "alpha" && text == "Child ")));
    assert!(before.iter().any(|event| matches!(event,
        ThreadEvent::Subagent { id, status: SubagentStatus::Failed, .. } if id == "beta")));
    assert_eq!(end(&before, StopReason::Completed), None);
}

fn split_stdout(step: &Value, marker: &str) -> (Value, Value) {
    let lines = step["stdout"].as_str().unwrap();
    let (first, rest) = lines.split_once('\n').unwrap();
    assert!(first.contains(marker));
    (
        json!({"stdout":format!("{first}\n")}),
        json!({"stdout":rest}),
    )
}

#[tokio::test]
async fn native_activity_links_distinct_start_and_completion_items() {
    let mut replay = Replay::start(&[turn(3, PROMPT), emit("native-activity.ndjson")]).await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(text(&events), "");
    assert!(events.iter().any(|event| matches!(event,
        ThreadEvent::NativeSubagentEntry { id, item: NativeSubagentItem::MessageChunk { text }, .. }
        if id == "reader" && text == "Found it.")));
    assert!(events.iter().any(|event| matches!(event,
        ThreadEvent::Subagent { id, status: SubagentStatus::Completed, title: Some(title), .. }
        if id == "reader" && title == "reader")));
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn an_anchored_interruption_stops_the_child_tool_and_refuses_its_pending_permission() {
    let activity = |kind| {
        frame(&json!({"method":"item/completed","params":{
            "threadId":SESSION,"turnId":"turn-1","item":{"id":kind,"type":"subAgentActivity",
                "agentThreadId":"native","kind":kind}
        }}))
    };
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        activity("started"),
        frame(&json!({"method":"item/started","params":{"threadId":"native","turnId":"child-turn",
            "item":{"id":"cmd","type":"commandExecution","command":"prepare","status":"inProgress"}
        }})),
        frame(&json!({"id":"child-permission","method":"item/commandExecution/requestApproval","params":{
            "threadId":"native","turnId":"child-turn","itemId":"cmd","command":"prepare",
            "cwd":"{{cwd}}","availableDecisions":["accept","cancel"]
        }})),
        activity("interrupted"),
        json!({"expect":{"id":"child-permission","result":{"decision":"decline"}}}),
        turn_end("turn-1", "completed"),
    ]).await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(
        events
            .iter()
            .any(|event| matches!(event, ThreadEvent::Subagent {
        id, status: SubagentStatus::Cancelled, ..
    } if id == "native"))
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, ThreadEvent::NativeSubagentEntry {
        id, item: NativeSubagentItem::ToolCallUpdate(update), ..
    } if id == "native" && update.status == Some(ToolStatus::Stopped)))
    );
    assert!(events.iter().any(|event| matches!(
        event,
        ThreadEvent::PermissionResolved {
            outcome: PermissionOutcome::Cancelled,
            ..
        }
    )));
    assert_eq!(end(&events, StopReason::Completed), None);
}
