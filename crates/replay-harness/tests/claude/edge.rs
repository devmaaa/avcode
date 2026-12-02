use super::*;

#[tokio::test]
async fn a_bash_heartbeat_updates_the_open_tool_until_its_result_arrives() {
    use avcode_events::ToolCallContent;

    let (before, after) = split_session("bash-progress.ndjson", "tool_progress", true);
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        before,
        json!({"wait_file":"finish-bash"}),
        after,
    ])
    .await;
    replay.prompt(PROMPT);
    assert!(matches!(
        replay.event().await,
        ThreadEvent::UserMessage { .. }
    ));
    assert!(
        matches!(replay.event().await, ThreadEvent::ToolCall(call) if call.id.0 == "running-bash")
    );
    assert!(matches!(replay.event().await,
        ThreadEvent::ToolCallUpdate(update) if update.id.0 == "running-bash"
            && update.status == Some(ToolStatus::InProgress)
            && update.content == Some(vec![ToolCallContent::Text { text: "Running for 3 seconds.".into() }])
    ));
    std::fs::write(replay.directory.path().join("finish-bash"), "").unwrap();
    let events = replay.until_end().await;
    assert!(matches!(events.as_slice(),
        [ThreadEvent::ToolCallUpdate(update), ThreadEvent::TurnEnd { .. }]
        if update.id.0 == "running-bash" && update.status == Some(ToolStatus::Completed)
            && update.content == Some(vec![ToolCallContent::Terminal { exit_code: None, output: "finished".into() }])
    ));
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn raw_initialize_report_is_checked_before_sending_the_prompt() {
    for (file, expected) in [
        ("initialize-signed-out.ndjson", StopReason::Completed),
        ("initialize-wider.ndjson", StopReason::Failed),
    ] {
        let mut replay = Replay::start(&[]).await;
        let mut plan = plan_with_handshake(
            &[
                message(PROMPT),
                write("prompt-received", "yes"),
                started("prompt"),
                emit("follow-up.ndjson"),
            ],
            None,
        );
        plan["steps"][1] = emit(file);
        std::fs::write(
            replay.directory.path().join("replay.json"),
            plan.to_string(),
        )
        .unwrap();
        replay.prompt(PROMPT);
        let events = replay.until_end().await;
        if expected == StopReason::Failed {
            assert!(
                end(&events, expected)
                    .unwrap()
                    .contains("unexpected permission mode")
            );
            assert!(!replay.directory.path().join("prompt-received").exists());
        } else {
            assert_eq!(end(&events, expected), None);
            assert_eq!(text(&events), "Same harness session.");
        }
    }
}

#[tokio::test]
async fn only_the_person_can_decline_a_question_in_every_mode() {
    for (mode, argument) in [
        (PermissionMode::Ask, "default"),
        (PermissionMode::ReadOnly, "dontAsk"),
        (PermissionMode::AcceptEdits, "acceptEdits"),
        (PermissionMode::AutoReview, "auto"),
        (PermissionMode::FullAccess, "bypassPermissions"),
    ] {
        let mut replay = Replay::start_with_mode(
            &[
                message(PROMPT),
                started("prompt"),
                emit("question.ndjson"),
                questions::deny("question"),
                modes::success(),
            ],
            mode,
            argument,
        )
        .await;
        replay.prompt(PROMPT);
        assert!(matches!(
            replay.event().await,
            ThreadEvent::UserMessage { .. }
        ));
        let ThreadEvent::QuestionRequested { id, question } = replay.event().await else {
            panic!("expected the question to wait");
        };
        assert_eq!(question.questions[0].text, "Which database?");
        assert_eq!(question.questions[0].options[0].label, "Postgres");
        replay
            .engine
            .send(Command::AnswerQuestion {
                thread: replay.thread.clone(),
                id: id.clone(),
                answer: avcode_events::QuestionAnswer::Declined,
                request: Some(RequestId(4)),
            })
            .unwrap();
        assert_eq!(
            replay.event().await,
            ThreadEvent::QuestionResolved {
                id,
                outcome: avcode_events::QuestionOutcome::Declined,
            }
        );
        assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    }
}

#[tokio::test]
async fn explicit_uuid_tags_route_content_and_early_tools() {
    let mut replay = Replay::start(&[message(PROMPT), emit("tagged-output.ndjson")]).await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(end(&events, StopReason::Completed), None);
    assert_eq!(text(&events), "Owned text.");
    assert!(events.iter().any(|event| matches!(event,
        ThreadEvent::ToolCallUpdate(update) if update.id.0 == "owned-tool"
            && update.status == Some(ToolStatus::Unresolved)
    )));
    assert!(
        !serde_json::to_string(&events)
            .unwrap()
            .contains("foreign-tool")
    );
}

#[tokio::test]
async fn provider_error_is_safe_and_preserves_real_context() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        emit("api-model-error.ndjson"),
    ])
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(end(&events, StopReason::Failed).unwrap().contains("model"));
    assert_eq!(text(&events), "Earlier answer.");
    assert!(
        !serde_json::to_string(&events)
            .unwrap()
            .contains("private-sentinel")
    );
    assert!(events.iter().any(|event| matches!(event,
        ThreadEvent::Usage(usage) if usage.context_used == Some(12) && usage.context_size == Some(200_000)
    )));
}

#[tokio::test]
async fn sign_in_exit_uses_safe_guidance_and_keeps_the_saved_id() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        json!({"stderr":"Unauthorized. Please run /login private-sentinel\n"}),
        json!({"exit":1}),
    ])
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(matches!(
        events.last(),
        Some(ThreadEvent::TurnEnd {
            failure: Some(avcode_events::TurnFailure::SignIn),
            ..
        })
    ));
    assert!(
        end(&events, StopReason::Failed)
            .unwrap()
            .contains("not signed in")
    );
    assert!(
        !serde_json::to_string(&events)
            .unwrap()
            .contains("private-sentinel")
    );
    let session = saved_id(replay.directory.path());
    write_plan(
        replay.directory.path(),
        &[message(PROMPT), started("prompt"), modes::success()],
        Some(&session),
    );
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn blocked_scope_requires_a_fresh_permission_and_shows_its_reason() {
    let restricted = frame(&json!({
        "type":"control_request", "request_id":"restricted",
        "request":{"subtype":"can_use_tool", "tool_name":"Bash", "tool_use_id":"restricted-tool",
            "input":{"command":"printf done"}, "blocked_path":"/outside/blocked",
            "title":"Review access outside the thread", "decision_reason":"Path outside the thread",
            "permission_suggestions":[{"type":"addDirectories","directories":["/outside/shared"],"destination":"session"}]},
    }));
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        modes::tool("ordinary"),
        modes::allow("ordinary"),
        restricted,
        lifecycle::permission_denied("restricted"),
        modes::success(),
    ])
    .await;
    replay.prompt(PROMPT);
    let (_, id, options) = expect_permission(&mut replay).await;
    let option = options
        .into_iter()
        .find(|option| option.kind == PermissionOptionKind::AllowAlways)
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
    let mut events = Vec::new();
    let permission = loop {
        let event = replay.event().await;
        if let ThreadEvent::PermissionRequest {
            id, options, grant, ..
        } = event
        {
            assert!(grant.is_none());
            assert_eq!(options.len(), 2);
            break id;
        }
        events.push(event);
    };
    let log = serde_json::to_string(&events).unwrap();
    assert!(log.contains("/outside/blocked"));
    assert!(log.contains("/outside/shared"));
    assert!(log.contains("Path outside the thread"));
    assert!(log.contains("Review access outside the thread"));
    let _ = replay
        .engine
        .answer_fixture_permission(Command::AnswerPermission {
            reviewed_through: None,
            request: None,
            thread: replay.thread.clone(),
            id: permission,
            outcome: PermissionOutcome::Selected {
                option: avcode_events::PermissionOptionId::new("reject_once"),
            },
        });
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn cancellation_settles_only_the_unfinished_foreground_tool() {
    let mut replay = Replay::start(&[
        message(PROMPT), started("prompt"), emit("incomplete-tool.ndjson"),
        interrupt(),
        frame(&json!({"type":"control_response","response":{"subtype":"success","request_id":"avcode-interrupt-{{prompt}}","response":{"still_queued":[]}}})),
        frame(&json!({"type":"result","subtype":"error_during_execution","terminal_reason":"aborted_tools"})),
    ]).await;
    replay.prompt(PROMPT);
    let mut events = Vec::new();
    loop {
        let event = replay.event().await;
        let waiting = matches!(&event, ThreadEvent::ToolCall(call) if call.id.0 == "live");
        events.push(event);
        if waiting {
            break;
        }
    }
    replay.cancel();
    events.extend(replay.until_end().await);
    let outcomes: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            ThreadEvent::ToolCallUpdate(update) => {
                update.status.map(|status| (update.id.0.as_str(), status))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        outcomes,
        [
            ("finished", ToolStatus::Completed),
            ("live", ToolStatus::Stopped)
        ]
    );
    assert_eq!(end(&events, StopReason::Cancelled), None);
}

#[tokio::test]
async fn tasks_can_be_updated_in_a_follow_up_turn() {
    use avcode_events::PlanEntryStatus;

    let mut replay = Replay::start(&[
        message(PROMPT), started("prompt"),
        frame(&json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":"TaskCreate","id":"created","input":{"subject":"Verify"}}]}})),
        frame(&json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"created","content":"Task #42 created successfully: Verify"}]}})),
        modes::success(),
        offer("Done", "follow-up"), started("follow-up"),
        frame(&json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":"TaskUpdate","id":"updated","input":{"taskId":"42","status":"completed"}}]}})),
        frame(&json!({"type":"user","tool_use_result":{"success":true,"taskId":"42","updatedFields":["status"]},"message":{"content":[{"type":"tool_result","tool_use_id":"updated","content":"Updated task #42 status"}]}})),
        modes::success(),
    ]).await;
    for (prompt, expected) in [
        (PROMPT, PlanEntryStatus::Pending),
        ("Done", PlanEntryStatus::Completed),
    ] {
        replay.prompt(prompt);
        let turn = replay.until_end().await;
        assert!(turn.iter().any(|event| matches!(event,
            ThreadEvent::Plan { entries } if entries.len() == 1
                && entries[0].content == "Verify" && entries[0].status == expected
        )));
        assert_eq!(end(&turn, StopReason::Completed), None);
    }
}

#[tokio::test]
async fn startup_prompt_hook_does_not_claim_a_previous_wake() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        frame(&json!({"type":"system","subtype":"hook_started","hook_event":"UserPromptSubmit","hook_name":"Test hook"})),
        frame(&json!({"type":"assistant","message":{"content":[{"type":"text","text":"Earlier wake."}]}})),
        write("hook-waiting", "yes"),
        json!({"wait_file":"release-hook"}),
        frame(&json!({"type":"system","subtype":"hook_response","hook_event":"UserPromptSubmit","outcome":"success"})),
        started("prompt"),
        emit("follow-up.ndjson"),
    ]).await;
    replay.prompt(PROMPT);
    assert!(matches!(
        replay.event().await,
        ThreadEvent::UserMessage { .. }
    ));
    wait_for(|| replay.directory.path().join("hook-waiting").is_file()).await;
    std::fs::write(replay.directory.path().join("release-hook"), "").unwrap();
    let events = replay.until_end().await;
    assert_eq!(text(&events), "Same harness session.");
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn claude_permission_controls_have_fixed_choices_even_with_unusual_suggestions() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        emit("permission-unusual-suggestions.ndjson"),
        lifecycle::permission_denied("unusual"),
        modes::success(),
    ])
    .await;
    replay.prompt(PROMPT);
    let (_, id, options) = expect_permission(&mut replay).await;
    assert_eq!(
        options.iter().map(|option| option.kind).collect::<Vec<_>>(),
        [
            PermissionOptionKind::AllowOnce,
            PermissionOptionKind::RejectOnce
        ]
    );
    replay
        .engine
        .answer_fixture_permission(Command::AnswerPermission {
            reviewed_through: None,
            thread: replay.thread.clone(),
            request: None,
            id,
            outcome: PermissionOutcome::Selected {
                option: options[1].id.clone(),
            },
        })
        .unwrap();
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn final_assistant_replaces_answer_and_reasoning_across_a_tool_row() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        emit("authoritative-assistant.ndjson"),
    ])
    .await;
    replay.prompt(PROMPT);
    let live = replay.until_end().await;
    assert_eq!(end(&live, StopReason::Completed), None);
    replay
        .engine
        .send(Command::ReplayThread {
            thread: replay.thread.clone(),
            after: None,
            request: Some(RequestId(100)),
            page: Some(avcode_events::ReplayPage {
                before: None,
                limit: 20,
                forward: false,
            }),
        })
        .unwrap();
    let EngineEvent::ThreadReplayPage { page, .. } = next(&mut replay.events).await else {
        panic!("expected a history page");
    };
    let events: Vec<_> = page.entries.into_iter().map(|entry| entry.event).collect();
    let tool = events
        .iter()
        .position(
            |event| matches!(event, ThreadEvent::ToolCall(call) if call.id.0 == "corrected-tool"),
        )
        .unwrap();
    for (item, corrected, text) in [
        ("message_item", "message_corrected", "Keep bar"),
        ("thought_item", "thought_corrected", ""),
    ] {
        let before = events[..tool]
            .iter()
            .find_map(|event| {
                let wire = serde_json::to_value(event).unwrap();
                (wire["type"] == item).then(|| wire["id"].clone())
            })
            .unwrap_or_else(|| panic!("missing {item} in {events:?}"));
        assert!(events[tool + 1..].iter().any(|event| {
            let wire = serde_json::to_value(event).unwrap();
            wire["type"] == corrected && wire["id"] == before && wire["text"] == text
        }));
    }
    assert_eq!(end(&events, StopReason::Completed), None);
}
