use avcode_events::{
    PermissionId, PermissionOption, PermissionOptionKind, PermissionOutcome, PermissionResolver,
    ToolStatus,
};

use super::*;

#[tokio::test]
async fn a_reported_path_is_a_structured_permission_target() {
    let mut replay = Replay::start(|dir| turn(dir, &[recording("permission-allow")])).await;
    replay.prompt(PROMPT);
    loop {
        match replay.event().await {
            ThreadEvent::PermissionRequest { target, .. } => {
                use avcode_events::{PermissionDescription, PermissionTarget};
                assert!(matches!(target, Some(PermissionTarget::Review {
                    description: PermissionDescription::Undescribed { .. },
                    target: Some(target), ..
                }) if *target == PermissionTarget::Path { path: "/project/greeting.txt".into() }));
                break;
            }
            ThreadEvent::TurnEnd { reason, .. } => panic!("ended before permission: {reason:?}"),
            _ => {}
        }
    }
}

async fn permission(replay: &mut Replay) -> (PermissionId, Vec<PermissionOption>) {
    loop {
        match replay.event().await {
            ThreadEvent::PermissionRequest {
                id,
                tool_call,
                options,
                grant,
                ..
            } => {
                assert_eq!(tool_call.0, "write-1");
                assert_eq!(grant, None);
                assert_eq!(
                    options.iter().map(|option| option.kind).collect::<Vec<_>>(),
                    [
                        PermissionOptionKind::AllowOnce,
                        PermissionOptionKind::RejectOnce
                    ]
                );
                return (id, options);
            }
            ended @ ThreadEvent::TurnEnd { .. } => {
                panic!("turn ended before permission: {ended:?}")
            }
            _ => {}
        }
    }
}

fn resolved(id: PermissionId, outcome: PermissionOutcome) -> ThreadEvent {
    ThreadEvent::PermissionResolved {
        id,
        outcome,
        by: PermissionResolver::Person,
    }
}

async fn selected(record: &str, rpc_id: Value, option: &str, index: usize) {
    let mut replay = Replay::start(|dir| {
        turn(
            dir,
            &[
                recording(record),
                message("While waiting."),
                json!({"expect":{"jsonrpc":"2.0","id":rpc_id,
            "result":{"outcome":{"outcome":"selected","optionId":option}}}}),
                completed(4),
            ],
        )
    })
    .await;
    replay.prompt(PROMPT);
    let (id, options) = permission(&mut replay).await;
    // Output keeps streaming while the engine has no permission answer.
    assert_eq!(
        replay.event().await,
        ThreadEvent::MessageChunk {
            text: "While waiting.".into()
        }
    );
    let outcome = PermissionOutcome::Selected {
        option: options[index].id.clone(),
    };
    let _ = replay
        .engine
        .answer_fixture_permission(Command::AnswerPermission {
            reviewed_through: None,
            request: None,
            thread: replay.thread.clone(),
            id: id.clone(),
            outcome: outcome.clone(),
        });
    assert_eq!(replay.event().await, resolved(id, outcome));
    let rest = replay.until_end().await;
    assert_eq!(end(&rest, StopReason::Completed), None);
    if index == 1 {
        assert!(
            rest.iter()
                .any(|event| matches!(event, ThreadEvent::ToolCallUpdate(update)
            if update.id.0 == "write-1" && update.status == Some(ToolStatus::Declined)))
        );
    }
}

#[tokio::test]
async fn permits_a_tool_once_with_the_original_string_request_id() {
    selected("permission-described", json!("permission-1"), "yes", 0).await;
}

#[tokio::test]
async fn refuses_a_tool_once_with_the_original_numeric_request_id() {
    selected("permission-refuse", json!(42), "no", 1).await;
}

#[tokio::test]
async fn identical_permissions_keep_boundary_request_ids_and_opaque_option_ids() {
    let ids = [
        json!(9007199254740993_i64),
        json!(i64::MIN),
        json!(i64::MAX),
        json!(""),
        json!("ünïcødé \"quoted\""),
        Value::Null,
    ];
    let choice = " choice: review!? ";
    let params = json!({
        "sessionId":SESSION,"toolCall":{"toolCallId":"write-1","kind":"read","title":"Read"},
        "options":[
            {"optionId":"allow","kind":"allow_once","name":"Same label"},
            {"optionId":choice,"kind":"reject_once","name":"Same label"}
        ]
    });
    let mut replay = Replay::start_in(
        |dir| {
            let mut steps: Vec<_> = ids.iter().map(|id| {
                let request = json!({
                    "jsonrpc":"2.0","id":id,"method":"session/request_permission","params":params
                });
                let raw = request.to_string().replace("ünïcødé", r"\u00fcn\u00efc\u00f8d\u00e9");
                json!({"stdout":format!("{raw}\n")})
            }).collect();
            for id in &ids {
                steps.push(json!({"expect":{"jsonrpc":"2.0","id":id,
                    "result":{"outcome":{"outcome":"selected","optionId":choice}}
                }}));
                steps.push(message("Answered."));
            }
            steps.push(completed(4));
            turn(dir, &steps)
        },
        PermissionMode::Ask,
    )
    .await;
    replay.prompt(PROMPT);
    let mut requests = Vec::new();
    for _ in &ids {
        let (id, options) = permission(&mut replay).await;
        assert!(!requests.contains(&id));
        assert_eq!(options[1].id.0, choice);
        assert_eq!(options[0].label, options[1].label);
        requests.push(id);
    }
    for (index, id) in requests.into_iter().enumerate() {
        let outcome = PermissionOutcome::Selected {
            option: avcode_events::PermissionOptionId::new(choice),
        };
        let _ = replay
            .engine
            .answer_fixture_permission(Command::AnswerPermission {
                reviewed_through: None,
                request: None,
                thread: replay.thread.clone(),
                id: id.clone(),
                outcome: outcome.clone(),
            });
        assert_eq!(replay.event().await, resolved(id, outcome));
        if index == 0 {
            assert!(
                matches!(replay.event().await, ThreadEvent::ToolCallUpdate(update)
                if update.id.0 == "write-1" && update.status == Some(ToolStatus::Declined))
            );
        }
        assert_eq!(
            replay.event().await,
            ThreadEvent::MessageChunk {
                text: "Answered.".into()
            }
        );
    }
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

fn cancellation_answer(id: &Value) -> Value {
    json!({"expect":{"jsonrpc":"2.0","id":id,"result":{"outcome":{"outcome":"cancelled"}}}})
}

#[tokio::test]
async fn withdraws_the_keyed_permission_when_the_harness_cancels_the_request() {
    let mut replay = Replay::start(|dir| turn(dir, &[
        recording("permission-allow"),
        json!({"wait_file":"withdraw"}),
        stdout(&json!({"jsonrpc":"2.0","method":"$/cancel_request","params":{"requestId":"permission-1"}})),
                cancellation_answer(&json!("permission-1")),
        completed(4),
    ])).await;
    replay.prompt(PROMPT);
    let (id, _) = permission(&mut replay).await;
    std::fs::write(replay.directory.path().join("withdraw"), []).unwrap();
    assert_eq!(
        replay.event().await,
        resolved(id, PermissionOutcome::Cancelled)
    );
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn cancel_answers_pending_permissions_and_reads_until_the_prompt_finishes() {
    let mut replay = Replay::start(|dir| {
        let mut steps = turn(dir, &[
            recording("permission-allow"),
                recording("permission-refuse"),
            json!({"expect":{"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":SESSION}}}),
                cancellation_answer(&json!("permission-1")),
                cancellation_answer(&json!(42)),
            recording("cancelled"),
        ]);
        steps.extend(legacy_mode(5, "default"));
        steps.extend([prompt(6, "More."), recording("follow-up")]);
        steps
    }).await;
    replay.prompt(PROMPT);
    let (first, _) = permission(&mut replay).await;
    let (second, _) = permission(&mut replay).await;
    replay.cancel();
    assert_eq!(replay.event().await, ThreadEvent::TurnStopRequested);
    assert_eq!(
        replay.event().await,
        resolved(first, PermissionOutcome::Cancelled)
    );
    assert_eq!(
        replay.event().await,
        resolved(second, PermissionOutcome::Cancelled)
    );
    let events = replay.until_end().await;
    assert!(
        events
            .iter()
            .any(|event| matches!(event, ThreadEvent::ToolCallUpdate(update)
        if update.status == Some(ToolStatus::Failed)))
    );
    assert_eq!(end(&events, StopReason::Cancelled), None);
    replay.prompt("More.");
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn permission_reaches_the_person_before_a_mode_change_is_acknowledged() {
    let mut replay = Replay::start_in(|dir| [
        initialize(), recording("initialize"), create(dir), recording("new-session"),
    ].into_iter().chain(legacy_mode(3, "accept-edits")).chain([
        prompt(4, PROMPT), message("Ready."),
        expect(5, "session/set_mode", &json!({"sessionId":SESSION,"modeId":"default"})),
        recording("permission-allow"),
        json!({"expect":{"jsonrpc":"2.0","id":"permission-1","result":{"outcome":{"outcome":"selected","optionId":"no"}}}}),
        response(5, &json!({})), completed(4),
    ]).collect(), PermissionMode::AcceptEdits).await;
    modes::ready(&mut replay).await;
    modes::narrow(&replay);
    let (id, options) = permission(&mut replay).await;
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
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn a_request_with_only_persistent_options_is_recorded_and_refused() {
    let mut replay = Replay::start(|dir| {
        turn(
            dir,
            &[
                recording("permission-only-persistent"),
                cancellation_answer(&json!("persistent")),
                completed(4),
            ],
        )
    })
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    let request = events
        .iter()
        .find_map(|event| match event {
            ThreadEvent::PermissionRequest {
                id, options, grant, ..
            } => {
                assert!(options.is_empty());
                assert!(grant.is_none());
                Some(id.clone())
            }
            _ => None,
        })
        .expect("the refusal should be recorded");
    assert!(events.contains(&resolved(request, PermissionOutcome::Cancelled)));
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn antigravity_read_only_is_rejected_before_starting_a_process() {
    let directory = tempfile::tempdir().unwrap();
    let (engine, mut events) = start(config(directory.path())).unwrap();
    engine
        .send(Command::StartThread {
            choice: Default::default(),
            initial_prompt: Some(PROMPT.into()),
            request: RequestId(1),
            driver: DriverSpec::Antigravity,
            parent: None,
            working_directory: Some(directory.path().to_str().unwrap().into()),
            permission_mode: PermissionMode::ReadOnly,
        })
        .unwrap();
    assert!(matches!(
        next(&mut events).await,
        EngineEvent::CommandRejected {
            kind: avcode_events::RejectionKind::PermissionModeUnsupported,
            ..
        }
    ));
}

#[tokio::test]
async fn an_edit_in_accept_edits_is_left_for_the_person_when_the_harness_asks() {
    let mut replay = Replay::start_in(|dir| {
        let mut request: Value = serde_json::from_str(
            include_str!("../../../engine/tests/recorded-sessions/acp/permission-described.ndjson")
                .lines().find(|line| !line.starts_with('#')).unwrap(),
        ).unwrap();
        let path = json!(dir.join("greeting.txt"));
        request["params"]["toolCall"]["locations"][0]["path"] = path.clone();
        request["params"]["toolCall"]["content"][0]["path"] = path;
        [
        initialize(), recording("initialize"), create(dir), recording("new-session"),
    ].into_iter().chain(legacy_mode(3, "accept-edits")).chain([
        prompt(4, PROMPT), stdout(&request),
        json!({"expect":{"jsonrpc":"2.0","id":"permission-1","result":{"outcome":{"outcome":"selected","optionId":"yes"}}}}),
        completed(4),
    ]).collect()
    }, PermissionMode::AcceptEdits).await;
    replay.prompt(PROMPT);
    let (id, options) = permission(&mut replay).await;
    let outcome = PermissionOutcome::Selected {
        option: options[0].id.clone(),
    };
    let _ = replay
        .engine
        .answer_fixture_permission(Command::AnswerPermission {
            reviewed_through: None,
            request: None,
            thread: replay.thread.clone(),
            id: id.clone(),
            outcome: outcome.clone(),
        });
    assert_eq!(replay.event().await, resolved(id, outcome));
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn a_reject_only_menu_waits_for_the_person_and_echoes_its_opaque_id() {
    let mut replay = Replay::start(|dir| {
        turn(
            dir,
            &[
                recording("permission-reject-only"),
                json!({"expect":{"jsonrpc":"2.0","id":"unusual","result":{"outcome":{
                    "outcome":"selected","optionId":"leave-unmodified"
                }}}}),
                completed(4),
            ],
        )
    })
    .await;
    replay.prompt(PROMPT);
    let (id, option) = loop {
        match replay.event().await {
            ThreadEvent::PermissionRequest { id, options, .. } => {
                let [option] = options.as_slice() else {
                    panic!("unexpected options: {options:?}")
                };
                assert_eq!(option.kind, PermissionOptionKind::RejectOnce);
                break (id, option.id.clone());
            }
            ended @ ThreadEvent::TurnEnd { .. } => panic!("expected the offered choice: {ended:?}"),
            _ => {}
        }
    };
    let outcome = PermissionOutcome::Selected { option };
    replay
        .engine
        .answer_fixture_permission(Command::AnswerPermission {
            reviewed_through: None,
            thread: replay.thread.clone(),
            request: None,
            id: id.clone(),
            outcome: outcome.clone(),
        })
        .unwrap();
    assert_eq!(replay.event().await, resolved(id, outcome));
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn an_allow_only_callback_can_be_refused_without_answering_its_neighbor() {
    let request = |id: &str| {
        stdout(&json!({
            "jsonrpc":"2.0", "id":id, "method":"session/request_permission",
            "params": {
                "sessionId":SESSION,
                "toolCall":{"toolCallId":id,"kind":"read","name":"read_file","locations":[{"path":"/project/notes"}]},
                "options":[{"optionId":"allow","name":"Allow","kind":"allow_once"}]
            }
        }))
    };
    let mut replay = Replay::start(|dir| {
        turn(
            dir,
            &[
                request("first"),
                request("second"),
                cancellation_answer(&json!("first")),
                json!({"expect":{"jsonrpc":"2.0","id":"second",
            "result":{"outcome":{"outcome":"selected","optionId":"allow"}}}}),
                completed(4),
            ],
        )
    })
    .await;
    replay.prompt(PROMPT);
    let mut requests = Vec::new();
    while requests.len() < 2 {
        if let ThreadEvent::PermissionRequest { id, options, .. } = replay.event().await {
            requests.push((id, options));
        }
    }
    for ((id, options), kind) in requests.into_iter().zip([
        PermissionOptionKind::RejectOnce,
        PermissionOptionKind::AllowOnce,
    ]) {
        let option = options
            .into_iter()
            .find(|option| option.kind == kind)
            .unwrap()
            .id;
        replay
            .engine
            .answer_fixture_permission(Command::AnswerPermission {
                thread: replay.thread.clone(),
                id,
                outcome: PermissionOutcome::Selected { option },
                request: None,
                reviewed_through: None,
            })
            .unwrap();
    }
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn an_unnamed_command_uses_the_session_folder_and_reviews_extra_input() {
    use avcode_events::{PermissionDescription, PermissionTarget};

    let mut replay = Replay::start(|dir| {
        turn(dir, &[
            stdout(&json!({"jsonrpc":"2.0","id":"ordinary","method":"session/request_permission","params":{
                "sessionId":SESSION,"_meta":{"private":"opaque"},
                "annotation":{"line":"exact\nvalue"},"absent":null,
                "toolCall":{"toolCallId":"command","kind":"execute","title":"List files",
                    "_meta":{"irrelevant":true},"rawInput":{"command":"ls -la","description":"List files"}},
                "options":[{"optionId":"allow","kind":"allow_once","name":"Allow"},
                           {"optionId":"reject","kind":"reject_once","name":"Reject"}]
            }})),
            json!({"expect":{"jsonrpc":"2.0","id":"ordinary","result":{"outcome":{"outcome":"selected","optionId":"allow"}}}}),
            completed(4),
        ])
    }).await;
    replay.prompt(PROMPT);
    let mut command = None;
    loop {
        match replay.event().await {
            ThreadEvent::ToolCall(call) if call.id.0 == "command" => command = Some(call),
            ThreadEvent::PermissionRequest { id, target, .. } => {
                let Some(PermissionTarget::Review {
                    description: PermissionDescription::Described { tool },
                    scope: Some(scope),
                    ..
                }) = target
                else {
                    panic!("the command requires a complete review");
                };
                assert!(tool.is_empty());
                assert!(scope.contains("The agent gave no tool name."));
                assert!(scope.contains("Working folder inherited from this session"));
                assert!(scope.contains(&json!(replay.directory.path()).to_string()));
                assert!(scope.contains(r#"{"annotation":{"line":"exact\nvalue"}}"#));
                assert!(!scope.contains("opaque"));
                let raw = command.unwrap().raw_input.unwrap();
                assert_eq!(
                    serde_json::from_str::<Value>(&raw).unwrap(),
                    json!({"command":"ls -la","description":"List files"})
                );
                replay
                    .engine
                    .answer_fixture_permission(Command::AnswerPermission {
                        reviewed_through: None,
                        thread: replay.thread.clone(),
                        request: None,
                        id,
                        outcome: PermissionOutcome::Selected {
                            option: avcode_events::PermissionOptionId::new("allow"),
                        },
                    })
                    .unwrap();
                break;
            }
            ThreadEvent::TurnEnd { .. } => panic!("expected a request for the command"),
            _ => {}
        }
    }
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn an_unknown_folder_key_keeps_the_input_and_qualifies_the_session_folder() {
    use avcode_events::{PermissionDescription, PermissionTarget};

    for folder_key in ["workdir", "dir_path"] {
        let input =
            json!({"command":"make clean","description":"clean",(folder_key):"/other/project"});
        let mut replay = Replay::start(|dir| turn(dir, &[
            stdout(&json!({"jsonrpc":"2.0","id":"folder","method":"session/request_permission","params":{
                "sessionId":SESSION,
                "toolCall":{"toolCallId":"exec","kind":"execute","title":"Clean","rawInput":input},
                "options":[{"optionId":"allow","kind":"allow_once","name":"Allow"},
                           {"optionId":"reject","kind":"reject_once","name":"Reject"}]
            }})),
            json!({"expect":{"jsonrpc":"2.0","id":"folder","result":{"outcome":{"outcome":"selected","optionId":"allow"}}}}),
            completed(4),
        ])).await;
        replay.prompt(PROMPT);
        let mut raw = None;
        loop {
            match replay.event().await {
                ThreadEvent::ToolCall(call) if call.id.0 == "exec" => raw = call.raw_input,
                ThreadEvent::PermissionRequest { id, target, .. } => {
                    let Some(PermissionTarget::Review {
                        description: PermissionDescription::Described { .. },
                        scope: Some(scope),
                        ..
                    }) = target
                    else {
                        panic!("expected a reviewable command");
                    };
                    assert!(!scope.contains("inherited"));
                    assert!(scope.contains(
                        "The agent did not state a working folder in a form avcode knows."
                    ));
                    assert!(scope.contains(&json!(replay.directory.path()).to_string()));
                    assert_eq!(serde_json::from_str::<Value>(&raw.unwrap()).unwrap(), input);
                    replay
                        .engine
                        .answer_fixture_permission(Command::AnswerPermission {
                            reviewed_through: None,
                            thread: replay.thread.clone(),
                            request: None,
                            id,
                            outcome: PermissionOutcome::Selected {
                                option: avcode_events::PermissionOptionId::new("allow"),
                            },
                        })
                        .unwrap();
                    break;
                }
                ThreadEvent::TurnEnd { .. } => panic!("expected a request for the command"),
                _ => {}
            }
        }
        assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    }
}
