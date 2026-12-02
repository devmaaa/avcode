//! Exact review input for Codex command and file approvals.

use super::*;

#[tokio::test]
async fn a_file_scope_approval_names_the_tool_carrying_its_patch() {
    // Schema-built app-server frames for a file change that asks for extra scope.
    let changes = json!([{"path":"/project/file","kind":{"type":"add"},"diff":"check this patch"}]);
    let scope = format!("/{}", "x".repeat(1024));
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        frame(
            &json!({"method":"item/started","params":{"threadId":SESSION,"turnId":"turn-1",
            "item":{"type":"fileChange","id":"edit","changes":changes}}}),
        ),
        frame(
            &json!({"id":47,"method":"item/fileChange/requestApproval","params":{
            "threadId":SESSION,"turnId":"turn-1","itemId":"edit","grantRoot":scope}}),
        ),
        json!({"expect":{"id":47,"result":{"decision":"decline"}}}),
        turn_end("turn-1", "completed"),
    ])
    .await;
    replay.prompt(PROMPT);
    let mut calls = std::collections::HashMap::<_, avcode_events::ToolCall>::new();
    loop {
        match replay.event().await {
            ThreadEvent::ToolCall(call) => {
                calls.insert(call.id.clone(), call);
            }
            ThreadEvent::ToolCallUpdate(update) => {
                calls.get_mut(&update.id).unwrap().apply(&update);
            }
            ThreadEvent::PermissionRequest {
                id,
                tool_call,
                options,
                target,
                ..
            } => {
                let tool = &calls[&tool_call];
                assert!(tool.content.iter().any(|content| matches!(content,
                    avcode_events::ToolCallContent::Diff(diff) if diff.new_text == "check this patch")),
                    "the scope approval keeps the actual edit on its named tool");
                let raw: Value = serde_json::from_str(tool.raw_input.as_deref().unwrap()).unwrap();
                assert_eq!(raw, changes);
                use avcode_events::{PermissionDescription, PermissionTarget};
                assert!(matches!(target,
                    Some(PermissionTarget::Review {
                        description: PermissionDescription::Described { .. },
                        scope: Some(scope_label), target: Some(target)
                    }) if scope_label.contains("rest of this session")
                        && *target == PermissionTarget::Path { path: scope }
                ));
                let option = options
                    .iter()
                    .find(|option| option.kind == PermissionOptionKind::RejectOnce)
                    .unwrap();
                replay
                    .engine
                    .answer_fixture_permission(Command::AnswerPermission {
                        reviewed_through: None,
                        thread: replay.thread.clone(),
                        request: None,
                        id,
                        outcome: PermissionOutcome::Selected {
                            option: option.id.clone(),
                        },
                    })
                    .unwrap();
                break;
            }
            ThreadEvent::TurnEnd { .. } => panic!("the patch approval never arrived"),
            _ => {}
        }
    }
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn a_long_command_approval_keeps_its_review_after_paging() {
    use avcode_events::{PermissionTarget, ReplayPage};

    // Schema-built approval, with an input larger than the inline tool budget.
    let command = format!("printf %s {}", "x".repeat(70 * 1024));
    let mut replay = Replay::start(&[
        turn(3, PROMPT), turn_reply(3, "turn-1"),
        frame(&json!({"id":48,"method":"item/commandExecution/requestApproval","params":{
            "threadId":SESSION,"turnId":"turn-1","itemId":"exec",
            "command":command,"networkApprovalContext":{"host":"example.test","protocol":"https"}
        }})),
        json!({"expect":{"id":48,"result":{"decision":"decline"}}}),
        turn_end("turn-1", "completed"),
    ]).await;
    replay.prompt(PROMPT);
    let mut tool = None;
    let (id, option) = loop {
        match replay.event().await {
            ThreadEvent::ToolCall(call) => tool = Some(call),
            ThreadEvent::PermissionRequest {
                id,
                tool_call,
                options,
                target,
                ..
            } => {
                assert_eq!(tool.as_ref().unwrap().id, tool_call);
                assert!(matches!(target,
                    Some(PermissionTarget::Review { target: Some(target), .. })
                        if matches!(target.as_ref(), PermissionTarget::NetworkHost { host } if host == "example.test")
                ));
                let option = options
                    .into_iter()
                    .find(|option| option.kind == PermissionOptionKind::RejectOnce)
                    .unwrap();
                break (id, option.id);
            }
            ThreadEvent::TurnEnd { .. } => panic!("the command approval never arrived"),
            _ => {}
        }
    };
    let tool = tool.unwrap();
    assert!(tool.raw_input.is_none());
    assert!(tool.payload.raw_input_bytes.is_some());
    let seq = tool.payload.raw_input_at.unwrap();
    replay
        .engine
        .send(Command::ReplayThread {
            thread: replay.thread.clone(),
            after: None,
            request: Some(RequestId(49)),
            page: Some(ReplayPage {
                before: Some(seq.next()),
                limit: 1,
                forward: false,
            }),
        })
        .unwrap();
    assert!(matches!(next(&mut replay.events).await,
        EngineEvent::ThreadReplayPage { page, .. }
        if matches!(page.entries.as_slice(), [entry] if entry.seq == seq
            && entry.event == ThreadEvent::ToolCall(tool))));

    replay
        .engine
        .send(Command::ReadToolContent {
            thread: replay.thread.clone(),
            seq,
            request: RequestId(50),
        })
        .unwrap();
    let EngineEvent::ToolContent {
        request: RequestId(50),
        raw_input: Some(raw),
        ..
    } = next(&mut replay.events).await
    else {
        panic!("the complete command must be readable by tool sequence");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&raw).unwrap()["command"],
        command
    );
    replay
        .engine
        .answer_fixture_permission(Command::AnswerPermission {
            reviewed_through: None,
            thread: replay.thread.clone(),
            request: None,
            id,
            outcome: PermissionOutcome::Selected { option },
        })
        .unwrap();
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}
