//! Replays Codex compatibility and permission edge cases through the engine.

use super::*;

#[tokio::test]
async fn mcp_startup_failures_are_scoped_and_deduplicated_until_recovery() {
    let startup = |thread: &str, status: &str| {
        frame(&json!({
            "method":"mcpServer/startupStatus/updated","params":{
                "threadId":thread,"name":"catalog","status":status,"error":"PRIVATE"
            }
        }))
    };
    let mut steps = handshake();
    let mut opened = open("workspace-write", "untrusted", "user", None);
    steps.push(opened.remove(0));
    steps.push(startup("other", "failed"));
    steps.push(startup(SESSION, "failed"));
    steps.extend(opened);
    steps.extend([
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        startup(SESSION, "failed"),
        turn_end("turn-1", "completed"),
        turn(4, "Continue."),
        turn_reply(4, "turn-2"),
        startup(SESSION, "failed"),
        startup(SESSION, "ready"),
        startup(SESSION, "failed"),
        turn_end("turn-2", "completed"),
    ]);
    let mut replay = Replay::with_plan(PermissionMode::Ask, &steps).await;
    for prompt in [PROMPT, "Continue."] {
        replay.prompt(prompt);
        let events = replay.until_end().await;
        assert_eq!(end(&events, StopReason::Completed), None);
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, ThreadEvent::ToolCall(call)
            if call.title == "Codex could not start MCP server catalog"))
                .count(),
            1
        );
        assert!(!serde_json::to_string(&events).unwrap().contains("PRIVATE"));
    }
}

#[tokio::test]
async fn a_legacy_permission_request_gets_a_typed_refusal() {
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        frame(
            &json!({"id":"legacy","method":"execCommandApproval","params":{"conversationId":SESSION,
            "callId":"command","command":["pwd"],"cwd":"{{cwd}}"}}),
        ),
        json!({"expect":{"id":"legacy","result":{"decision":{"denied":{"rejection":""}}}}}),
        turn_end("turn-1", "completed"),
    ])
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, ThreadEvent::PermissionRequest { .. }))
    );
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn early_errors_belong_only_to_the_confirmed_turn() {
    let error = |turn: &str, category: &str| {
        frame(&json!({"method":"error","params":{
            "threadId":SESSION,"turnId":turn,"willRetry":false,
            "error":{"codexErrorInfo":category,"message":"PRIVATE"}
        }}))
    };
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        error("turn-1", "unauthorized"),
        error("foreign", "usageLimitExceeded"),
        turn_reply(3, "turn-1"),
        turn_end("turn-1", "completed"),
        turn(4, "Continue."),
        turn_reply(4, "turn-2"),
        error("turn-1", "unauthorized"),
        turn_end("turn-2", "completed"),
    ])
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    let detail = end(&events, StopReason::Failed).unwrap();
    assert!(detail.contains("Sign in with the Codex CLI"), "{detail}");
    assert_eq!(text(&events), "");
    assert!(!detail.contains("PRIVATE"));
    replay.prompt("Continue.");
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn thread_identity_and_profile_are_verified_before_a_prompt() {
    for (id, profile, hint) in [
        (Value::Null, Value::Null, "invalid response to thread/start"),
        (
            json!(SESSION),
            json!({"id":":workspace","extends":null}),
            "permission mode",
        ),
    ] {
        let mut steps = handshake();
        steps.extend(
            open("workspace-write", "untrusted", "user", None)
                .into_iter()
                .take(1),
        );
        steps.push(frame(&json!({"id":2,"result":{"thread":{"id":id},"cwd":"{{cwd}}",
            "approvalPolicy":"untrusted","approvalsReviewer":"user","activePermissionProfile":profile,
            "sandbox":{"type":"workspaceWrite","writableRoots":[],"networkAccess":false,
              "excludeTmpdirEnvVar":true,"excludeSlashTmp":true}}})));
        steps.push(frame(
            &json!({"method":"thread/started","params":{"thread":{"id":SESSION}}}),
        ));
        let mut replay = Replay::with_plan(PermissionMode::Ask, &steps).await;
        replay.prompt(PROMPT);
        let events = replay.until_end().await;
        let detail = end(&events, StopReason::Failed).unwrap();
        assert!(detail.contains(hint), "{detail}");
    }
}

#[tokio::test]
async fn only_an_attached_root_can_ask_for_standalone_mcp_permission() {
    let request = |id: &str, thread: &str| {
        frame(&json!({"id":id,
        "method":"mcpServer/elicitation/request","params":{"threadId":thread,"turnId":null,
            "serverName":"catalog","mode":"form","message":"Allow catalogue lookup?",
            "_meta":{"codex_approval_kind":"mcp_tool_call","tool_name":"lookup"},
            "requestedSchema":{"type":"object","properties":{}}}}))
    };
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        request("foreign", "other"),
        request("root", SESSION),
        turn_reply(3, "turn-1"),
        json!({"expect":{"id":"foreign","result":{"action":"decline","content":null}}}),
        json!({"expect":{"id":"root","result":{"action":"decline","content":null}}}),
        turn_end("turn-1", "completed"),
    ])
    .await;
    replay.prompt(PROMPT);
    loop {
        match replay.event().await {
            ThreadEvent::PermissionRequest {
                id,
                options,
                subagent,
                ..
            } => {
                assert!(subagent.is_none());
                let _ = replay
                    .engine
                    .answer_fixture_permission(Command::AnswerPermission {
                        reviewed_through: None,
                        request: None,
                        thread: replay.thread.clone(),
                        id,
                        outcome: PermissionOutcome::Selected {
                            option: options[1].id.clone(),
                        },
                    });
                break;
            }
            ThreadEvent::TurnEnd { reason, .. } => panic!("permission was absent: {reason:?}"),
            _ => {}
        }
    }
    let events = replay.until_end().await;
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, ThreadEvent::PermissionRequest { .. }))
    );
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn retrying_rate_limit_is_visible_until_the_turn_recovers_or_is_stopped() {
    for stop in [false, true] {
        let mut steps = vec![
            turn(3, PROMPT),
            turn_reply(3, "turn-1"),
            frame(
                &json!({"method":"error","params":{"threadId":SESSION,"turnId":"turn-1","willRetry":true,
                "error":{"message":"PRIVATE provider diagnostic","codexErrorInfo":{"responseStreamDisconnected":{"httpStatusCode":429}}}}}),
            ),
        ];
        if stop {
            steps.push(interrupt(4));
        } else {
            steps.push(json!({"wait_file":"recover"}));
        }
        steps.push(turn_end(
            "turn-1",
            if stop { "interrupted" } else { "completed" },
        ));
        let mut replay = Replay::start(&steps).await;
        replay.prompt(PROMPT);
        loop {
            match replay.event().await {
                ThreadEvent::ToolCall(call) => {
                    assert!(call.title.contains("limit"));
                    assert!(call.title.contains("retry"));
                    assert!(!serde_json::to_string(&call).unwrap().contains("PRIVATE"));
                    break;
                }
                ThreadEvent::TurnEnd { reason, .. } => panic!("retry was not visible: {reason:?}"),
                _ => {}
            }
        }
        if stop {
            replay.cancel();
        } else {
            std::fs::write(replay.directory.path().join("recover"), []).unwrap();
        }
        let reason = if stop {
            StopReason::Cancelled
        } else {
            StopReason::Completed
        };
        assert_eq!(end(&replay.until_end().await, reason), None);
    }
}

#[tokio::test]
async fn resume_keeps_the_saved_identity_on_writer_conflict_or_archive() {
    let mut replay = Replay::start(&[turn(3, PROMPT), emit("answer.ndjson")]).await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    replay.engine.shutdown();
    (replay.engine, replay.events) = open_engine(replay.directory.path());
    for (message, hint) in [
        (
            "thread codex-thread already has an active writer (pid 1234)",
            "another Codex process",
        ),
        ("session codex-thread is archived", "Unarchive"),
    ] {
        let mut steps = handshake();
        steps.extend(
            open("workspace-write", "untrusted", "user", Some(SESSION))
                .into_iter()
                .take(1),
        );
        steps.push(frame(
            &json!({"id":2,"error":{"code":-32600,"message":message}}),
        ));
        write_plan(replay.directory.path(), &steps);
        replay.prompt("Resume.");
        let events = replay.until_end().await;
        assert!(end(&events, StopReason::Failed).unwrap().contains(hint));
        assert!(!events.contains(&ThreadEvent::HarnessSessionReset));
    }
    let mut steps = handshake();
    steps.extend(open("workspace-write", "untrusted", "user", Some(SESSION)));
    steps.extend([turn(3, "Resume."), emit("answer.ndjson")]);
    write_plan(replay.directory.path(), &steps);
    replay.prompt("Resume.");
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn stop_retries_registration_and_retires_the_process_after_root_completion() {
    let mut resumed = handshake();
    resumed.extend(open("workspace-write", "untrusted", "user", Some(SESSION)));
    resumed.extend([turn(3, "Resume."), emit("answer.ndjson")]);
    let (before, _) = split("interrupted.ndjson", "turn/completed", false);
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        json!({"replace_plan":plan(&resumed)}),
        before,
        interrupt(4),
        frame(&json!({"id":4,"error":{"code":-32600,"message":"no active turn to interrupt"}})),
        interrupt(5),
        frame(&json!({"id":5,"result":{}})),
        frame(&json!({"method":"item/agentMessage/delta","params":{"threadId":SESSION,"turnId":"turn-1","itemId":"answer","delta":"Interrupt acknowledged."}})),
        frame(&json!({"method":"item/started","params":{"threadId":"late-child","turnId":"child-turn","item":{"type":"commandExecution","id":"cmd","status":"inProgress"}}})),
        turn_end("turn-1", "interrupted"),
    ]).await;
    replay.prompt(PROMPT);
    loop {
        if matches!(replay.event().await, ThreadEvent::MessageChunk { .. }) {
            break;
        }
    }
    replay.cancel();
    let stopped = replay.until_end().await;
    assert_eq!(text(&stopped), "Interrupt acknowledged.");
    assert_eq!(end(&stopped, StopReason::Cancelled), None);
    replay.prompt("Resume.");
    let events = replay.until_end().await;
    assert_eq!(text(&events), "Hello, world.");
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn refuses_an_older_app_server_before_sending_a_prompt() {
    let mut steps = handshake();
    steps[1] = frame(&json!({"id":1,"result":{"userAgent":"avcode/0.156.1 (macOS; aarch64)"}}));
    steps.truncate(2);
    steps.push(json!("hang"));
    let mut replay = Replay::with_plan(PermissionMode::Ask, &steps).await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(
        end(&events, StopReason::Failed)
            .unwrap()
            .contains("0.171.0")
    );
    assert_eq!(text(&events), "");
}

#[tokio::test]
async fn rejecting_a_command_declines_without_stopping_when_decline_was_not_offered() {
    permission(
        "reject-advertised-command.ndjson",
        json!("exec-review"),
        PermissionOptionKind::RejectOnce,
        "decline",
        ToolStatus::Declined,
    )
    .await;
}

#[tokio::test]
async fn a_network_only_permission_shows_its_scope_without_offering_an_unlisted_allow() {
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        frame(&json!({"method":"item/started","params":{"threadId":SESSION,"turnId":"turn-1","item":{"id":"exec","type":"commandExecution","command":"curl https://example.test"}}})),
        frame(&json!({"id":"retry","method":"item/commandExecution/requestApproval","params":{"threadId":SESSION,"turnId":"turn-1","itemId":"exec","command":"curl https://example.test","cwd":"{{cwd}}","networkApprovalContext":{"host":"example.test","protocol":"https"},"additionalPermissions":{"fileSystem":{"write":["/cache"],"entries":[{"access":"read","path":{"type":"glob_pattern","pattern":"/docs/**/*.md"}}]}},"reason":"Fetch the test data.","availableDecisions":[{"applyNetworkPolicyAmendment":{"network_policy_amendment":{"host":"example.test","action":"allow"}}},"cancel"]}})),
        json!({"expect":{"id":"retry","result":{"decision":"decline"}}}),
        turn_end("turn-1", "interrupted"),
    ]).await;
    replay.prompt(PROMPT);
    let mut scope = String::new();
    let (id, option) = loop {
        match replay.event().await {
            ThreadEvent::ToolCall(call) => scope.push_str(&serde_json::to_string(&call).unwrap()),
            ThreadEvent::PermissionRequest {
                id, options, grant, ..
            } => {
                assert!(grant.is_none());
                let [option] = options.as_slice() else {
                    panic!("expected only the offered safe negative decision");
                };
                assert_eq!(option.id.0, "decline");
                break (id, option.id.clone());
            }
            ThreadEvent::TurnEnd { reason, .. } => panic!("permission was absent: {reason:?}"),
            _ => {}
        }
    };
    // The typed target is only the host, so the command travels as raw input.
    assert!(scope.contains(r#"\"command\":\"curl https://example.test\""#));
    assert!(scope.contains(r#"\"networkApprovalContext\""#));
    assert!(scope.contains("https access to example.test"));
    assert!(scope.contains("Write access to /cache"));
    assert!(scope.contains("Read access to /docs/**/*.md"));
    assert!(scope.contains("Working folder"));
    assert!(scope.contains("Fetch the test data."));
    let _ = replay
        .engine
        .answer_fixture_permission(Command::AnswerPermission {
            reviewed_through: None,
            request: None,
            thread: replay.thread.clone(),
            id,
            outcome: PermissionOutcome::Selected { option },
        });
    assert_eq!(end(&replay.until_end().await, StopReason::Cancelled), None);
}

#[tokio::test]
async fn an_mcp_approval_question_in_read_only_echoes_cancel_under_its_native_id() {
    let mut replay = Replay::with_mode(
        "read-only",
        "never",
        "user",
        PermissionMode::ReadOnly,
        &[
            turn_with(3, SESSION, PROMPT, "never", "user", json!({"type":"readOnly","networkAccess":false})),
            turn_reply(3, "turn-1"),
            frame(&json!({"id":"ask","method":"item/tool/requestUserInput","params":{
                "threadId":SESSION,"turnId":"turn-1","itemId":"mcp-call",
                "questions":[{"id":"mcp_tool_call_approval_catalog","isOther":false,"isSecret":false,
                    "options":[{"label":"Allow"},{"label":"Cancel"}]}]
            }})),
            json!({"expect":{"id":"ask","result":{"answers":{
                "mcp_tool_call_approval_catalog":{"answers":["Cancel"]}
            }}}}),
            turn_end("turn-1", "completed"),
        ],
    ).await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(events.iter().any(|event| matches!(event,
        ThreadEvent::PermissionResolved {
            by: PermissionResolver::Mode,
            outcome: PermissionOutcome::Selected { option },
            ..
        } if option.0 == "decline")));
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn a_model_reroute_is_visible_only_on_the_turn_that_reported_it() {
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        frame(
            &json!({"method":"model/rerouted","params":{"threadId":SESSION,"turnId":"turn-1",
            "fromModel":"model-a","toModel":"model-b","reason":"highRiskCyberActivity"}}),
        ),
        turn_end("turn-1", "completed"),
        turn(4, "Continue."),
        emit("follow-up.ndjson"),
    ])
    .await;
    let saw_reroute = |events: &[ThreadEvent]| {
        events.iter().any(|event| {
            matches!(event, ThreadEvent::ToolCall(call)
            if call.title == "Codex switched from model-a to model-b for this turn")
        })
    };
    replay.prompt(PROMPT);
    let first = replay.until_end().await;
    assert!(saw_reroute(&first));
    assert!(first.iter().any(|event| {
        serde_json::to_string(event)
            .unwrap()
            .contains("turn_model_rerouted")
    }));
    replay.prompt("Continue.");
    let next = replay.until_end().await;
    assert!(!saw_reroute(&next));
    assert_eq!(end(&next, StopReason::Completed), None);
}

#[tokio::test]
async fn a_grant_waits_for_the_person_if_codex_only_offers_refusals() {
    let (before, after) = split("permission-allow.ndjson", "requestApproval", true);
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        before,
        json!({"expect":{"id":"permission","result":{"decision":"accept"}}}),
        emit("permission-unusual-options.ndjson"),
        json!({"expect":{"id":"unusual","result":{"decision":"decline"}}}),
        after,
    ])
    .await;
    replay.prompt(PROMPT);
    let mut ids = Vec::new();
    for choice in ["acceptForThread", "decline"] {
        let (id, options) = loop {
            match replay.event().await {
                ThreadEvent::PermissionRequest { id, options, .. } => break (id, options),
                ended @ ThreadEvent::TurnEnd { .. } => panic!("missing request: {ended:?}"),
                _ => {}
            }
        };
        if choice == "decline" {
            assert!(
                options
                    .iter()
                    .all(|option| option.kind == PermissionOptionKind::RejectOnce)
            );
        }
        let selected = options
            .into_iter()
            .find(|option| option.id.0 == choice)
            .unwrap()
            .id;
        replay
            .engine
            .answer_fixture_permission(Command::AnswerPermission {
                reviewed_through: None,
                thread: replay.thread.clone(),
                request: None,
                id: id.clone(),
                outcome: PermissionOutcome::Selected {
                    option: selected.clone(),
                },
            })
            .unwrap();
        assert!(
            matches!(replay.event().await, ThreadEvent::PermissionResolved {
            id: resolved, outcome: PermissionOutcome::Selected { option }, by: PermissionResolver::Person
        } if resolved == id && option == selected)
        );
        ids.push(id);
    }
    assert_ne!(ids[0], ids[1]);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn a_managed_network_request_can_omit_the_command_and_folder() {
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        frame(&json!({"id":"network","method":"item/commandExecution/requestApproval","params":{
            "threadId":SESSION,"turnId":"turn-1","itemId":"exec","command":null,"cwd":null,
            "commandActions":null,"networkApprovalContext":{"host":"example.test","protocol":"https"},
            "availableDecisions":["accept","cancel"]
        }})),
        json!({"expect":{"id":"network","result":{"decision":"decline"}}}),
        turn_end("turn-1", "completed"),
    ]).await;
    replay.prompt(PROMPT);
    loop {
        match replay.event().await {
            ThreadEvent::PermissionRequest {
                id,
                target,
                grant,
                options,
                ..
            } => {
                assert!(target.is_some());
                assert!(grant.is_none());
                assert!(
                    options
                        .iter()
                        .any(|option| option.kind == PermissionOptionKind::AllowOnce)
                );
                let _ = replay
                    .engine
                    .answer_fixture_permission(Command::AnswerPermission {
                        reviewed_through: None,
                        request: None,
                        thread: replay.thread.clone(),
                        id,
                        outcome: PermissionOutcome::Selected {
                            option: options
                                .into_iter()
                                .find(|option| option.id.0 == "decline")
                                .unwrap()
                                .id,
                        },
                    });
                break;
            }
            ThreadEvent::TurnEnd { .. } => {
                panic!("managed network permission was declined before review")
            }
            _ => {}
        }
    }
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn an_owned_background_command_keeps_its_output_and_exit_after_turn_end() {
    let command = |method: &str, params: Value| frame(&json!({"method":method,"params":params}));
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        command("item/started", json!({"threadId":SESSION,"turnId":"turn-1","item":{"id":"background","type":"commandExecution","processId":"p1","status":"inProgress","source":"unifiedExecStartup","command":"task"}})),
        turn_end("turn-1", "completed"),
        json!({"wait_file":"exit-command"}),
        command("item/commandExecution/outputDelta", json!({"threadId":SESSION,"turnId":"turn-1","itemId":"background","delta":"after turn"})),
        command("item/completed", json!({"threadId":SESSION,"turnId":"turn-1","item":{"id":"background","type":"commandExecution","processId":"different","status":"completed","exitCode":123}})),
        command("item/completed", json!({"threadId":SESSION,"turnId":"turn-1","item":{"id":"background","type":"commandExecution","processId":"p1","status":"completed","exitCode":0}})),
        json!("hang"),
    ]).await;
    replay.prompt(PROMPT);
    let first = replay.until_end().await;
    assert!(
        !first
            .iter()
            .any(|event| matches!(event, ThreadEvent::ToolCallUpdate(update)
        if update.id.0.ends_with("background") && update.status == Some(ToolStatus::Unresolved)))
    );
    std::fs::write(replay.directory.path().join("exit-command"), []).unwrap();
    let mut logged = false;
    loop {
        if let ThreadEvent::ToolCallUpdate(update) = replay.event().await {
            assert!(update.id.0.ends_with("background"));
            let content = serde_json::to_string(&update.content).unwrap();
            logged |= content.contains("after turn");
            if update.status == Some(ToolStatus::Completed) {
                assert!(logged);
                assert!(content.contains("Exit status 0"));
                break;
            }
        }
    }
}

#[tokio::test]
async fn restart_settles_a_background_command_without_inventing_its_exit() {
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        frame(&json!({"method":"item/started","params":{"threadId":SESSION,"turnId":"turn-1",
            "item":{"id":"background","type":"commandExecution","command":"task","processId":"p",
                "status":"inProgress"}
        }})),
        turn_end("turn-1", "completed"),
        json!("hang"),
    ]).await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    replay.engine.shutdown();

    let (mut engine, _) = open_engine(replay.directory.path());
    engine.shutdown();
    let store =
        avcode_storage::Store::open(replay.directory.path().join("threads.sqlite")).unwrap();
    let last = store
        .read_after(&replay.thread, None)
        .unwrap()
        .into_iter()
        .last()
        .unwrap()
        .event;
    assert!(matches!(last, ThreadEvent::ToolCallUpdate(update)
        if update.id.0.ends_with("background") && update.status == Some(ToolStatus::Unresolved)
        && update.raw_output.is_none()));
}
