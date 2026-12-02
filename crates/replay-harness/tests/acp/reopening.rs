use super::*;

async fn stopped() -> Replay {
    let mut replay = Replay::start(|dir| turn(dir, &[completed(4)])).await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    replay.engine.shutdown();
    replay
}

fn restart(replay: &mut Replay, plan: impl FnOnce(&Path) -> Vec<Value>) {
    let dir = replay.directory.path();
    write_plan(dir, &plan(dir));
    (replay.engine, replay.events) = start(config(dir)).unwrap();
}

fn continued(id: u32) -> [Value; 5] {
    let [set, ack] = legacy_mode(id, "default");
    [
        set,
        ack,
        prompt(id + 1, "Continue."),
        message("New answer."),
        completed(id + 1),
    ]
}

fn load(dir: &Path) -> [Value; 3] {
    [
        initialize(),
        recording("initialize"),
        reopen(2, "session/load", dir),
    ]
}

async fn assert_continued(replay: &mut Replay) {
    replay.prompt("Continue.");
    let events = replay.until_end().await;
    assert_eq!(end(&events, StopReason::Completed), None);
    assert_eq!(text(&events), "New answer.");
    assert!(!events.contains(&ThreadEvent::HarnessSessionReset));
}

#[tokio::test]
async fn prefers_resume_to_load_when_both_are_advertised() {
    let mut replay = stopped().await;
    restart(&mut replay, |dir| {
        [
            initialize(),
            recording("resume-offered"),
            reopen(2, "session/resume", dir),
            recording("resume"),
        ]
        .into_iter()
        .chain(continued(3))
        .collect()
    });
    assert_continued(&mut replay).await;
}

#[tokio::test]
async fn tries_load_if_the_advertised_resume_method_is_unavailable() {
    let mut replay = stopped().await;
    restart(&mut replay, |dir| {
        [
            initialize(), recording("resume-offered"), reopen(2, "session/resume", dir),
            rpc_error(2, -32601), reopen(3, "session/load", dir),
            response(3, &json!({"modes":{"currentModeId":"default","availableModes":[{"id":"default","name":"Ask"}]}})),
        ]
        .into_iter().chain(continued(4)).collect()
    });
    assert_continued(&mut replay).await;
}

#[tokio::test]
async fn a_large_history_has_its_own_budget_and_is_discarded() {
    let mut replay = stopped().await;
    restart(&mut replay, |dir| {
        let line = update(&json!({"sessionUpdate":"agent_message_chunk",
            "content":{"type":"text","text":"x".repeat(512 * 1024)}}));
        load(dir)
            .into_iter()
            .chain([
                json!({"repeat": {"text": line["stdout"], "count": 65}}),
                recording("load"),
            ])
            .chain(continued(3))
            .collect()
    });
    assert_continued(&mut replay).await;
}

#[tokio::test]
async fn other_load_errors_and_missing_modes_keep_the_saved_id_for_the_next_turn() {
    let mut replay = stopped().await;
    let failures = [
        (
            rpc_error(2, -32602),
            "Antigravity rejected ACP session/load (error -32602)",
        ),
        (
            rpc_error(2, -32603),
            "Antigravity rejected ACP session/load (error -32603)",
        ),
        (
            recording("load-without-modes"),
            "Antigravity did not report permission modes for the saved harness session",
        ),
    ];
    restart(&mut replay, |dir| {
        load(dir)
            .into_iter()
            .chain([failures[0].0.clone()])
            .collect()
    });
    for (index, (_, expected)) in failures.iter().enumerate() {
        replay.prompt(PROMPT);
        let events = replay.until_end().await;
        assert!(!events.contains(&ThreadEvent::HarnessSessionReset));
        assert_eq!(end(&events, StopReason::Failed), Some(*expected));
        let dir = replay.directory.path();
        let mut steps = Vec::from(load(dir));
        if let Some((reply, _)) = failures.get(index + 1) {
            steps.push(reply.clone());
        } else {
            steps.push(recording("load"));
            steps.extend(continued(3));
        }
        write_plan(dir, &steps);
    }
    assert_continued(&mut replay).await;
}

#[tokio::test]
async fn cancellation_during_load_keeps_the_saved_id() {
    let mut replay = stopped().await;
    restart(&mut replay, |dir| {
        load(dir)
            .into_iter()
            .chain([json!({"write":{"path":"loading","text":""}}), json!("hang")])
            .collect()
    });
    replay.prompt(PROMPT);
    wait_for_file(&replay.directory.path().join("loading")).await;
    let dir = replay.directory.path();
    let steps: Vec<_> = load(dir)
        .into_iter()
        .chain([recording("load")])
        .chain(continued(3))
        .collect();
    write_plan(dir, &steps);
    replay.cancel();
    assert_eq!(end(&replay.until_end().await, StopReason::Cancelled), None);
    assert_continued(&mut replay).await;
}

#[tokio::test]
async fn an_unreadable_saved_session_is_reported_and_keeps_its_id() {
    let mut replay = stopped().await;
    restart(&mut replay, |dir| {
        load(dir)
            .into_iter()
            .chain([recording("unreadable-history")])
            .collect()
    });
    for _ in 0..2 {
        replay.prompt(PROMPT);
        let events = replay.until_end().await;
        assert!(!events.contains(&ThreadEvent::HarnessSessionReset));
        assert_eq!(
            end(&events, StopReason::Failed),
            Some(
                "Antigravity could not read the saved harness session. Start a new thread to continue."
            )
        );
    }
}

#[tokio::test]
async fn prompt_errors_after_successful_reopen_keep_the_saved_session() {
    let mut replay = stopped().await;
    let dir = replay.directory.path();
    let [set_mode, confirm_mode] = legacy_mode(3, "default");
    let steps = |error| {
        load(dir)
            .into_iter()
            .chain([
                recording("load"),
                set_mode.clone(),
                confirm_mode.clone(),
                prompt(4, PROMPT),
                error,
            ])
            .collect::<Vec<_>>()
    };
    let broken = steps(recording("unreadable-prompt-history"));
    let signed_out = steps(stdout(&json!({"jsonrpc":"2.0","id":4,"error":{
        "code":-32000,"message":"Authentication required"
    }})));
    let damaged =
        "Antigravity could not read the saved harness session. Start a new thread to continue.";
    restart(&mut replay, |_| broken.clone());
    for (plan, detail) in [
        (&broken, damaged),
        (&broken, damaged),
        (
            &signed_out,
            "Antigravity requires authentication. Sign in using the Antigravity CLI, then retry.",
        ),
    ] {
        write_plan(replay.directory.path(), plan);
        replay.prompt(PROMPT);
        let events = replay.until_end().await;
        assert_eq!(end(&events, StopReason::Failed), Some(detail));
        assert!(!events.contains(&ThreadEvent::HarnessSessionReset));
    }
}

#[tokio::test]
async fn reopening_preserves_child_ownership_without_replaying_historical_state() {
    use avcode_events::{NativeSubagentItem, SubagentStatus};

    for method in ["session/load", "session/resume"] {
        let mut replay = stopped().await;
        restart(&mut replay, |dir| {
            let capabilities = json!({
                "loadSession":true,"sessionCapabilities":{"resume":(method == "session/resume").then(|| json!({}))}
            });
            let [set, ack] = legacy_mode(3, "default");
            vec![
                initialize(),
                response(
                    1,
                    &json!({"protocolVersion":1,"agentCapabilities":capabilities}),
                ),
                reopen(2, method, dir),
                update(
                    &json!({"sessionUpdate":"subagent_update","sessionId":"child",
                    "state":{"state":"running"}}),
                ),
                response(
                    2,
                    &json!({"modes":{"currentModeId":"default","availableModes":[{"id":"default"}]}}),
                ),
                set,
                ack,
                prompt(4, PROMPT),
                stdout(&json!({"jsonrpc":"2.0","method":"session/update","params":{
                    "sessionId":"child","update":{"sessionUpdate":"agent_message_chunk",
                    "content":{"type":"text","text":"Current child activity."}}
                }})),
                completed(4),
            ]
        });
        replay.prompt(PROMPT);
        let events = replay.until_end().await;
        assert_eq!(end(&events, StopReason::Completed), None);
        assert_eq!(
            events
                .iter()
                .any(|event| matches!(event, ThreadEvent::Subagent {
            id, status: SubagentStatus::Running, ..
        } if id == "child")),
            method == "session/resume"
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, ThreadEvent::NativeSubagentEntry {
            id, item: NativeSubagentItem::MessageChunk { text }, ..
        } if id == "child" && text == "Current child activity."))
        );
    }
}

#[tokio::test]
async fn a_resumed_session_materializes_an_update_without_waiting_for_a_tool_start() {
    let mut replay = stopped().await;
    restart(&mut replay, |dir| {
        let [set, ack] = legacy_mode(3, "default");
        vec![
            initialize(),
            recording("resume-offered"),
            reopen(2, "session/resume", dir),
            recording("resume"),
            set,
            ack,
            prompt(4, PROMPT),
            recording("native-tools"),
            completed(4),
        ]
    });
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    let mut commands = events.iter().filter_map(|event| match event {
        ThreadEvent::ToolCall(call) if call.id.0 == "command" => Some(call),
        _ => None,
    });
    let command = commands.next().expect("a completion creates the tool row");
    assert_eq!(command.status, avcode_events::ToolStatus::Completed);
    assert_eq!(commands.next(), None);
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn a_missing_resume_uses_nested_load_and_root_configuration() {
    // ACP v1 configuration with Antigravity compatibility evidence for the
    // nested capability and the reused implementation-defined error code.
    let mut replay = stopped().await;
    restart(&mut replay, |dir| {
        let mode = json!([{"id":"mode","type":"select","category":"mode","currentValue":"default",
            "options":[{"value":"default"},{"value":"auto"}]}]);
        vec![
            initialize(),
            response(
                1,
                &json!({"protocolVersion":1,"agentCapabilities":{
                    "sessionCapabilities":{"resume":{},"load":{}}
                }}),
            ),
            reopen(2, "session/resume", dir),
            stdout(&json!({"jsonrpc":"2.0","id":2,"error":{"code":-32000,
                "message":"Failed to read session saved-sess; retry, or load it with session/load"}})),
            reopen(3, "session/load", dir),
            update(&json!({"sessionUpdate":"config_option_update","configOptions":mode})),
            response(3, &json!({})),
            expect(
                4,
                "session/set_config_option",
                &json!({
                    "sessionId":SESSION,"configId":"mode","value":"default"
                }),
            ),
            response(4, &json!({"configOptions":mode})),
            prompt(5, "Continue."),
            message("New answer."),
            completed(5),
        ]
    });
    assert_continued(&mut replay).await;
}

#[tokio::test]
async fn an_unclassified_acp_error_with_the_auth_code_uses_a_generic_diagnostic() {
    let mut replay = Replay::start(|dir| {
        turn(
            dir,
            &[stdout(&json!({"jsonrpc":"2.0","id":4,"error":{
                "code":-32000,"message":"private implementation detail"
            }}))],
        )
    })
    .await;
    replay.prompt(PROMPT);
    assert_eq!(
        end(&replay.until_end().await, StopReason::Failed),
        Some("Antigravity rejected ACP session/prompt (error -32000)")
    );
}

#[tokio::test]
async fn gap_sparse_load_reply_allows_ordered_mode_confirmation() {
    let mut replay = stopped().await;
    restart(&mut replay, |dir| {
        load(dir)
            .into_iter()
            .chain([
                response(2, &json!({})),
                update(&json!({"sessionUpdate":"current_mode_update","currentModeId":"default"})),
            ])
            .chain(continued(3))
            .collect()
    });
    assert_continued(&mut replay).await;
}

#[tokio::test]
async fn gap_resume_services_an_announced_child_before_its_reply() {
    let mut replay = stopped().await;
    restart(&mut replay, |dir| {
        [
            initialize(), recording("resume-offered"),
            reopen(2, "session/resume", dir),
            update(&json!({"sessionUpdate":"subagent_update","sessionId":"child",
                "state":{"state":"requires_action"}})),
            stdout(&json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"child",
                "update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Live child reply."}}}})),
            stdout(&json!({"jsonrpc":"2.0","id":"resume-permission","method":"session/request_permission",
                "params":{"sessionId":"child","toolCall":{"toolCallId":"child-tool","kind":"edit",
                    "title":"Edit child note","rawInput":{"content":"live"}},
                    "options":[{"optionId":"no","name":"Refuse","kind":"reject_once"}]}})),
            json!({"expect":{"jsonrpc":"2.0","id":"resume-permission",
                "result":{"outcome":{"outcome":"selected","optionId":"no"}}}}),
            recording("resume"),
        ].into_iter().chain(continued(3)).collect()
    });
    replay.prompt("Continue.");
    let mut seen_child_reply = false;
    loop {
        match replay.event().await {
            ThreadEvent::NativeSubagentEntry {
                id,
                item: avcode_events::NativeSubagentItem::MessageChunk { text },
                ..
            } if id == "child" && text == "Live child reply." => seen_child_reply = true,
            ThreadEvent::PermissionRequest {
                id,
                subagent: Some(child),
                ..
            } => {
                assert_eq!(child, "child");
                replay
                    .engine
                    .answer_fixture_permission(Command::AnswerPermission {
                        thread: replay.thread.clone(),
                        request: None,
                        id,
                        reviewed_through: None,
                        outcome: avcode_events::PermissionOutcome::Selected {
                            option: avcode_events::PermissionOptionId::new("no"),
                        },
                    })
                    .unwrap();
                break;
            }
            ThreadEvent::TurnEnd { detail, .. } => {
                panic!("resume ended before its callback: {detail:?}")
            }
            _ => {}
        }
    }
    assert!(seen_child_reply);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}
