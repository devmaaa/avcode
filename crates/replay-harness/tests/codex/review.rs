//! Codex app-server behavior at the turn and permission boundaries.

use super::*;
use avcode_events::{PermissionId, PermissionModeCause, PermissionOption, ToolCallId};

#[tokio::test]
async fn a_steered_turn_never_publishes_earlier_output() {
    let mut replay = Replay::start(&[turn(3, PROMPT), emit("steered.ndjson")]).await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(text(&events).is_empty());
    assert!(
        end(&events, StopReason::Failed)
            .unwrap()
            .contains("already running")
    );
}

#[tokio::test]
async fn child_approvals_go_to_the_person_and_child_withdrawals_match() {
    let (first, rest) = split("subagent-approval.ndjson", "rootTurnId", true);
    let (second, tail) = split_stdout(&rest, "exec-still-waiting");
    let (withdraw, tail) = split_stdout(&tail, "serverRequest/resolved");
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        first,
        reply(json!(10), json!({"decision":"accept"})),
        second,
        json!({"wait_file":"withdraw-child"}),
        withdraw,
        reply(json!(18), json!({"decision":"decline"})),
        tail,
    ])
    .await;
    replay.prompt(PROMPT);
    let (id, tool, options) = next_permission(&mut replay).await;
    assert!(tool.0.contains("child-thread"));
    answer(&replay, id, &options, PermissionOptionKind::AllowOnce);
    let (id, _, _) = next_permission(&mut replay).await;
    let (still_waiting, _, options) = next_permission(&mut replay).await;
    std::fs::write(replay.directory.path().join("withdraw-child"), []).unwrap();
    assert_eq!(
        replay.event().await,
        ThreadEvent::PermissionResolved {
            id,
            outcome: PermissionOutcome::Cancelled,
            by: PermissionResolver::Person
        }
    );
    answer(
        &replay,
        still_waiting,
        &options,
        PermissionOptionKind::RejectOnce,
    );
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn a_child_request_buffered_after_parent_completion_gets_a_refusal() {
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        emit("child-after-parent.ndjson"),
        reply(json!(17), json!({"decision":"decline"})),
        turn(4, "Continue."),
        emit("follow-up.ndjson"),
    ])
    .await;
    replay.prompt(PROMPT);
    let first = replay.until_end().await;
    assert!(
        !first
            .iter()
            .any(|event| matches!(event, ThreadEvent::PermissionRequest { .. }))
    );
    assert_eq!(end(&first, StopReason::Completed), None);
    replay.prompt("Continue.");
    let second = replay.until_end().await;
    assert_eq!(text(&second), "Second turn.");
    assert_eq!(end(&second, StopReason::Completed), None);
}

#[tokio::test]
async fn mcp_approvals_use_permissions_and_ordinary_questions_use_person_input() {
    let mut steps = vec![turn(3, PROMPT), turn_reply(3, "turn-1")];
    let mut frames = recorded_frames("mcp-approval.ndjson").into_iter();
    for response in [
        reply(json!("mcp"), json!({"action":"decline","content":null})),
        reply(
            json!(11),
            json!({"answers":{"mcp_tool_call_approval_example":{"answers":["Cancel"]}}}),
        ),
        reply(
            json!(12),
            json!({"permissions":{"network":{"enabled":true},"fileSystem":{"write":["/outside"]}},"scope":"turn"}),
        ),
        json!({"expect_line": format!("{}\n", reply(json!(13), json!({
            "answers":{"other_question":{"answers":["Markdown"]}}
        }))["expect"])}),
        reply(json!(14), json!({"action":"decline","content":null})),
        reply(json!(15), json!({"action":"decline","content":null})),
    ] {
        steps.push(frames.next().unwrap());
        steps.push(response);
    }
    steps.extend(frames);
    let mut replay = Replay::start(&steps).await;
    replay.prompt(PROMPT);
    for choice in [
        PermissionOptionKind::RejectOnce,
        PermissionOptionKind::RejectOnce,
        PermissionOptionKind::AllowOnce,
    ] {
        let (id, _, options) = next_permission(&mut replay).await;
        assert_eq!(
            options.iter().map(|option| option.kind).collect::<Vec<_>>(),
            [
                PermissionOptionKind::AllowOnce,
                PermissionOptionKind::RejectOnce
            ]
        );
        answer(&replay, id, &options, choice);
    }
    let id = questions::next_question(&mut replay).await.0;
    questions::answer(&replay, id, "other_question", "Markdown");
    let id = questions::next_question(&mut replay).await.0;
    replay
        .engine
        .send(Command::AnswerQuestion {
            thread: replay.thread.clone(),
            id,
            answer: avcode_events::QuestionAnswer::Declined,
            request: None,
        })
        .unwrap();
    let tail = replay.until_end().await;
    assert!(tail.iter().any(|event| matches!(
        event,
        ThreadEvent::QuestionResolved {
            outcome: avcode_events::QuestionOutcome::Declined,
            ..
        }
    )));
    assert_eq!(end(&tail, StopReason::Completed), None);
}

#[tokio::test]
async fn accept_edits_answers_inside_and_asks_the_person_about_outside() {
    let mut source = recorded_frames("accept-edits.ndjson").into_iter();
    let mut steps = vec![turn(3, PROMPT), turn_reply(3, "turn-1")];
    steps.extend(source.by_ref().take(2));
    steps.push(reply(json!(15), json!({"decision":"accept"})));
    steps.extend(source.by_ref().take(2));
    steps.push(reply(json!(16), json!({"decision":"decline"})));
    steps.extend(source);
    let mut replay = Replay::with_mode(
        "workspace-write",
        "untrusted",
        "user",
        PermissionMode::AcceptEdits,
        &steps,
    )
    .await;
    replay.prompt(PROMPT);
    let (inside, _, options) = next_permission(&mut replay).await;
    assert!(
        options
            .iter()
            .all(|option| option.kind != PermissionOptionKind::AllowAlways)
    );
    assert_eq!(
        replay.event().await,
        ThreadEvent::PermissionResolved {
            id: inside,
            outcome: PermissionOutcome::Selected {
                option: avcode_events::PermissionOptionId::new("accept")
            },
            by: PermissionResolver::Mode
        }
    );
    let (outside, _, options) = next_permission(&mut replay).await;
    assert!(
        options
            .iter()
            .all(|option| option.kind != PermissionOptionKind::AllowAlways)
    );
    answer(&replay, outside, &options, PermissionOptionKind::RejectOnce);
    let events = replay.until_end().await;
    assert!(events.iter().any(|event| matches!(
        event,
        ThreadEvent::PermissionResolved {
            by: PermissionResolver::Person,
            ..
        }
    )));
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn reversed_file_permissions_keep_paths_scoped_to_each_item() {
    let patch = |id: &str, path: &str| {
        frame(&json!({"method":"item/fileChange/patchUpdated","params":{
            "threadId":SESSION,"turnId":"turn-1","itemId":id,
            "changes":[{"path":path,"kind":{"type":"add"},"diff":"test"}]
        }}))
    };
    let permission = |id: u64, item: &str| {
        frame(&json!({"id":id,"method":"item/fileChange/requestApproval",
            "params":{"threadId":SESSION,"turnId":"turn-1","itemId":item,"grantRoot":null}
        }))
    };
    let mut replay = Replay::with_mode(
        "workspace-write",
        "untrusted",
        "user",
        PermissionMode::AcceptEdits,
        &[
            turn(3, PROMPT),
            turn_reply(3, "turn-1"),
            patch("inside", "{{cwd}}/inside.txt"),
            patch("outside", "{{cwd}}/../outside.txt"),
            permission(31, "outside"),
            reply(json!(31), json!({"decision":"decline"})),
            permission(32, "inside"),
            reply(json!(32), json!({"decision":"accept"})),
            turn_end("turn-1", "completed"),
        ],
    )
    .await;
    replay.prompt(PROMPT);
    let (id, tool, options) = next_permission(&mut replay).await;
    assert!(tool.0.ends_with("outside"));
    answer(&replay, id, &options, PermissionOptionKind::RejectOnce);
    let (id, tool, _) = next_permission(&mut replay).await;
    assert!(tool.0.ends_with("inside"));
    let events = replay.until_end().await;
    assert!(events.iter().any(|event| matches!(event, ThreadEvent::PermissionResolved { id: resolved, by: PermissionResolver::Mode, .. } if resolved == &id)));
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn mcp_permission_before_item_start_updates_the_same_placeholder() {
    let mut replay = Replay::start(&[
        turn(3, PROMPT), turn_reply(3, "turn-1"),
        frame(&json!({"id":77,"method":"item/tool/requestUserInput","params":{
            "threadId":SESSION,"turnId":"turn-1","itemId":"mcp-call",
            "questions":[{"id":"mcp_tool_call_approval_mcp-call","isOther":false,"isSecret":false,
                "options":[{"label":"Allow"},{"label":"Cancel"}]}]
        }})),
        reply(json!(77),json!({"answers":{"mcp_tool_call_approval_mcp-call":{"answers":["Cancel"]}}})),
        frame(&json!({"method":"item/started","params":{"threadId":SESSION,"turnId":"turn-1",
            "item":{"id":"mcp-call","type":"mcpToolCall","server":"catalog","tool":"lookup"}}})),
        turn_end("turn-1","completed"),
    ]).await;
    replay.prompt(PROMPT);
    let (id, tool, options) = next_permission(&mut replay).await;
    answer(&replay, id, &options, PermissionOptionKind::RejectOnce);
    let events = replay.until_end().await;
    assert!(
        events
            .iter()
            .any(|event| matches!(event, ThreadEvent::ToolCallUpdate(update)
        if update.id == tool && update.title.as_deref() == Some("catalog: lookup")))
    );
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn auto_review_passes_an_inside_file_permission_to_the_person() {
    let (before, _) = split("accept-edits.ndjson", "requestApproval", true);
    let mut prompt = turn(3, PROMPT);
    prompt["expect"]["params"]["approvalPolicy"] = json!("on-request");
    prompt["expect"]["params"]["approvalsReviewer"] = json!("auto_review");
    let mut replay = Replay::with_mode(
        "workspace-write",
        "on-request",
        "auto_review",
        PermissionMode::AutoReview,
        &[
            prompt,
            turn_reply(3, "turn-1"),
            before,
            reply(json!(15), json!({"decision":"decline"})),
            turn_end("turn-1", "completed"),
        ],
    )
    .await;
    replay.prompt(PROMPT);
    let (id, _, options) = next_permission(&mut replay).await;
    answer(&replay, id, &options, PermissionOptionKind::RejectOnce);
    let events = replay.until_end().await;
    assert!(events.iter().any(|event| matches!(
        event,
        ThreadEvent::PermissionResolved {
            by: PermissionResolver::Person,
            ..
        }
    )));
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn missing_settings_fail_before_the_prompt() {
    let mut steps = handshake();
    steps.push(open("workspace-write", "untrusted", "user", None).remove(0));
    steps.push(recorded_frames("settings-replies.ndjson").remove(0));
    steps.extend([turn(3, PROMPT), emit("answer.ndjson")]);
    let mut replay = Replay::with_plan(PermissionMode::Ask, &steps).await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(text(&events).is_empty());
    assert!(
        end(&events, StopReason::Failed)
            .unwrap()
            .contains("permission mode")
    );
}

#[tokio::test]
async fn a_refused_reviewer_falls_back_through_the_thread_log() {
    let mut second = handshake();
    second.extend(open("workspace-write", "untrusted", "user", None));
    second.extend([turn(3, PROMPT), emit("answer.ndjson")]);

    let mut first = handshake();
    first.push(open("workspace-write", "on-request", "auto_review", None).remove(0));
    first.push(json!({"replace_plan":plan(&second)}));
    first.push(recorded_frames("settings-replies.ndjson").remove(2));
    let mut replay = Replay::with_plan(PermissionMode::AutoReview, &first).await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(events.contains(&ThreadEvent::PermissionModeChanged {
        requested: PermissionMode::AutoReview,
        effective: PermissionMode::Ask,
        cause: PermissionModeCause::Harness,
    }));
    assert_eq!(text(&events), "Hello, world.");
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn a_wider_resume_fails_without_replacing_the_saved_session() {
    let mut replay = Replay::start(&[turn(3, PROMPT), emit("answer.ndjson")]).await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);

    replay.engine.shutdown();
    let mut steps = handshake();
    steps.push(open("workspace-write", "untrusted", "user", Some(SESSION)).remove(0));
    steps.push(recorded_frames("settings-replies.ndjson").remove(1));
    write_plan(replay.directory.path(), &steps);
    (replay.engine, replay.events) = open_engine(replay.directory.path());
    replay.prompt("After restart.");
    let events = replay.until_end().await;
    assert!(!events.contains(&ThreadEvent::HarnessSessionReset));
    assert!(text(&events).is_empty());
    assert!(
        end(&events, StopReason::Failed)
            .unwrap()
            .contains("permission mode")
    );
}

#[tokio::test]
async fn managed_full_access_refusal_reopens_in_auto_review() {
    let mut second = handshake();
    second.extend(open("workspace-write", "on-request", "auto_review", None));
    let mut prompt = turn(3, PROMPT);
    prompt["expect"]["params"]["approvalPolicy"] = json!("on-request");
    prompt["expect"]["params"]["approvalsReviewer"] = json!("auto_review");
    second.extend([prompt, emit("answer.ndjson")]);

    let mut first = handshake();
    first.push(open("danger-full-access", "never", "user", None).remove(0));
    first.push(json!({"replace_plan":plan(&second)}));
    first.push(recorded_frames("settings-replies.ndjson").remove(3));
    let mut replay = Replay::with_plan(PermissionMode::FullAccess, &first).await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(events.contains(&ThreadEvent::PermissionModeChanged {
        requested: PermissionMode::FullAccess,
        effective: PermissionMode::AutoReview,
        cause: PermissionModeCause::Harness,
    }));
    assert_eq!(text(&events), "Hello, world.");
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn a_command_grant_stays_in_avcode_and_matches_the_exact_folder() {
    let mut steps = vec![turn(3, PROMPT), turn_reply(3, "turn-1")];
    let mut frames = recorded_frames("command-grant.ndjson").into_iter();
    for (id, decision) in [(20, "accept"), (21, "accept"), (22, "decline")] {
        steps.push(frames.next().unwrap());
        steps.push(reply(json!(id), json!({"decision":decision})));
    }
    steps.extend(frames);
    let mut replay = Replay::start(&steps).await;
    replay.prompt(PROMPT);
    let (first, _, options) = next_permission(&mut replay).await;
    answer(&replay, first, &options, PermissionOptionKind::AllowAlways);
    let (same, _, _) = next_permission(&mut replay).await;
    assert!(
        matches!(replay.event().await, ThreadEvent::PermissionResolved {
        id, by: PermissionResolver::Grant, ..
    } if id == same)
    );
    let (other, _, options) = next_permission(&mut replay).await;
    answer(&replay, other, &options, PermissionOptionKind::RejectOnce);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

fn recorded_frames(file: &str) -> Vec<Value> {
    std::fs::read_to_string(session_path(file))
        .unwrap()
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| frame(&serde_json::from_str(line).unwrap()))
        .collect()
}

async fn next_permission(replay: &mut Replay) -> (PermissionId, ToolCallId, Vec<PermissionOption>) {
    loop {
        match replay.event().await {
            ThreadEvent::PermissionRequest {
                id,
                tool_call,
                options,
                ..
            } => return (id, tool_call, options),
            ThreadEvent::TurnEnd { detail, .. } => {
                panic!("expected a permission request, got {detail:?}")
            }
            _ => {}
        }
    }
}

fn answer(
    replay: &Replay,
    id: PermissionId,
    options: &[PermissionOption],
    kind: PermissionOptionKind,
) {
    let option = options
        .iter()
        .find(|option| option.kind == kind)
        .unwrap()
        .id
        .clone();
    let _ = replay
        .engine
        .answer_fixture_permission(Command::AnswerPermission {
            reviewed_through: None,
            request: None,
            thread: replay.thread.clone(),
            id,
            outcome: PermissionOutcome::Selected { option },
        });
}

fn reply(id: Value, result: Value) -> Value {
    let mut step = json!({"expect":{}});
    step["expect"]["id"] = id;
    step["expect"]["result"] = result;
    step
}

fn split_stdout(step: &Value, boundary: &str) -> (Value, Value) {
    let stdout = step["stdout"].as_str().unwrap();
    let offset = stdout.find(boundary).unwrap();
    let (head, tail) = stdout.split_at(offset + stdout[offset..].find('\n').unwrap() + 1);
    (json!({"stdout":head}), json!({"stdout":tail}))
}
