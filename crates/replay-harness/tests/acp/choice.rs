//! The models and reasoning levels of an ACP session, and a choice passed
//! through `session/set_config_option`.
//!
//! Built from the ACP v1 schema (`NewSessionResponse.configOptions`,
//! `SessionConfigOption` with the `model` and `thought_level` categories,
//! `SetSessionConfigOptionRequest` and its response); no recorded Antigravity
//! session contains them yet. Confirm at the first real run which options
//! Antigravity offers and how it refuses a value.

use avcode_events::{CatalogueKey, Harness, ModelChoice, ModelChoiceRefusal};

use super::*;

fn options(model: &str) -> Value {
    json!([
        {"id": "model", "name": "Model", "category": "model", "type": "select",
         "currentValue": model,
         "options": [
            {"value": "fast", "name": "Fast", "description": "Quick answers"},
            {"value": "deep", "name": "Deep", "description": "Careful work"}
         ]},
        {"id": "effort", "name": "Thinking", "category": "thought_level", "type": "select",
         "currentValue": "medium",
         "options": [{"value": "low", "name": "Low"}, {"value": "medium", "name": "Medium"}]}
    ])
}

fn set(id: u32, option: &str, value: &str) -> Value {
    expect(
        id,
        "session/set_config_option",
        &json!({"sessionId": SESSION, "configId": option, "value": value}),
    )
}

#[tokio::test]
async fn a_session_reports_its_options_and_takes_or_refuses_a_choice() {
    let directory = tempfile::tempdir().unwrap();
    let steps: Vec<Value> = [
        initialize(),
        recording("initialize"),
        create(directory.path()),
        response(
            2,
            &json!({"sessionId": SESSION,
                "modes": {"currentModeId": "default", "availableModes": [
                    {"id": "default", "name": "Ask"}, {"id": "accept-edits", "name": "Accept edits"},
                    {"id": "auto", "name": "Auto"}]},
                "configOptions": options("fast")}),
        ),
    ]
    .into_iter()
    .chain(legacy_mode(3, "default"))
    .chain([
        set(4, "model", "deep"),
        response(4, &json!({"configOptions": options("deep")})),
        set(5, "effort", "ultra"),
        rpc_error(5, -32602),
        prompt(6, PROMPT),
        message("Hello."),
        completed(6),
    ])
    .collect();
    write_plan(directory.path(), &steps);
    let config = EngineConfig::default()
        .antigravity(
            AcpConfig::antigravity(env!("CARGO_BIN_EXE_avcode-replay-harness"))
                .harness_version("1.5.12"),
        )
        .cancel_grace(Duration::from_secs(2));
    let (engine, mut events) = start(config).unwrap();
    let choice = ModelChoice {
        model: Some("deep".into()),
        reasoning_level: Some("ultra".into()),
    };
    let _ = engine.send(Command::StartThread {
        choice: choice.clone(),
        initial_prompt: Some(PROMPT.into()),
        request: RequestId(1),
        driver: DriverSpec::Antigravity,
        parent: None,
        working_directory: Some(directory.path().to_str().unwrap().into()),
        permission_mode: PermissionMode::Ask,
    });
    let mut thread = Vec::new();
    let mut catalogues = Vec::new();
    loop {
        match next(&mut events).await {
            EngineEvent::Thread { entry, .. } => {
                let ended = matches!(entry.event, ThreadEvent::TurnEnd { .. });
                thread.push(entry.event);
                if ended {
                    break;
                }
            }
            EngineEvent::HarnessCatalogueChanged { catalogue } => catalogues.push(catalogue),
            _ => {}
        }
    }
    assert_eq!(thread[1], ThreadEvent::ModelChoiceChanged { choice });
    assert_eq!(end(&thread, StopReason::Completed), None);
    for expected in [
        ThreadEvent::ModelChoiceRefused {
            model: None,
            reasoning_level: Some("ultra".into()),
            reason: ModelChoiceRefusal::UnknownValue,
        },
        ThreadEvent::ThreadModelReported {
            model: "deep".into(),
        },
        ThreadEvent::ReasoningLevelReported {
            level: "medium".into(),
        },
    ] {
        assert!(thread.contains(&expected), "{expected:?} in {thread:?}");
    }
    let catalogue = catalogues
        .first()
        .expect("catalogue from the fresh session");
    assert_eq!(
        catalogue.key,
        CatalogueKey::Harness {
            harness: Harness::Antigravity
        }
    );
    assert_eq!(catalogue.harness_version.as_deref(), Some("1.5.12"));
    assert_eq!(catalogue.default_model.as_deref(), Some("fast"));
    assert_eq!(catalogue.default_reasoning_level.as_deref(), Some("medium"));
    assert_eq!(catalogue.models.len(), 2);
}

#[tokio::test]
async fn a_model_reply_or_root_update_cannot_widen_the_mode_before_the_prompt() {
    for (reply_mode, update_mode, root, succeeds) in [
        ("auto", None, SESSION, false),
        ("default", Some("auto"), SESSION, false),
        ("default", Some("auto"), "foreign", true),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let configuration = |model: &str, mode: &str| {
            let mut options = options(model);
            options.as_array_mut().unwrap().push(json!({
                "id": "mode", "category": "mode", "type": "select", "currentValue": mode,
                "options": [{"value": "default"}, {"value": "auto"}]
            }));
            options
        };
        let mut steps = vec![
            initialize(),
            recording("initialize"),
            create(directory.path()),
            response(
                2,
                &json!({"sessionId": SESSION, "configOptions": configuration("fast", "default")}),
            ),
            set(3, "mode", "default"),
            response(
                3,
                &json!({"configOptions": configuration("fast", "default")}),
            ),
            set(4, "model", "deep"),
        ];
        if let Some(mode) = update_mode {
            steps.push(stdout(
                &json!({"jsonrpc":"2.0", "method":"session/update", "params":{
                    "sessionId":root, "update":{"sessionUpdate":"config_option_update",
                        "configOptions":configuration("deep", mode)}
                }}),
            ));
        }
        steps.extend([
            response(
                4,
                &json!({"configOptions": configuration("deep", reply_mode)}),
            ),
            prompt(5, PROMPT),
            completed(5),
        ]);
        write_plan(directory.path(), &steps);
        let (engine, mut events) = start(config(directory.path())).unwrap();
        let _ = engine.send(Command::StartThread {
            choice: ModelChoice {
                model: Some("deep".into()),
                reasoning_level: None,
            },
            initial_prompt: Some(PROMPT.into()),
            request: RequestId(1),
            driver: DriverSpec::Antigravity,
            parent: None,
            working_directory: Some(directory.path().to_str().unwrap().into()),
            permission_mode: PermissionMode::Ask,
        });
        loop {
            if let EngineEvent::Thread { entry, .. } = next(&mut events).await
                && let ThreadEvent::TurnEnd { reason, detail, .. } = entry.event
            {
                assert_eq!(
                    reason,
                    if succeeds {
                        StopReason::Completed
                    } else {
                        StopReason::Failed
                    }
                );
                if !succeeds {
                    assert!(
                        detail
                            .unwrap()
                            .contains("did not confirm the ACP permission mode")
                    );
                }
                break;
            }
        }
    }
}

#[tokio::test]
async fn clearing_a_model_choice_restores_the_initial_reported_value() {
    assert_model_reset("fast", true).await;
}

#[tokio::test]
async fn clearing_an_acp_choice_never_echoes_an_overlong_reported_default() {
    assert_model_reset(&format!("{}x", "é".repeat(100)), false).await;
}

async fn assert_model_reset(reported: &str, restores: bool) {
    let directory = tempfile::tempdir().unwrap();
    let mut steps = vec![
        initialize(),
        recording("initialize"),
        create(directory.path()),
        response(
            2,
            &json!({"sessionId":SESSION,
                "modes":{"currentModeId":"default","availableModes":[{"id":"default"}]},
                "configOptions":options(reported)
            }),
        ),
    ];
    steps.extend(legacy_mode(3, "default"));
    steps.extend([
        set(4, "model", "deep"),
        response(4, &json!({"configOptions":options("deep")})),
        prompt(5, PROMPT),
        completed(5),
    ]);
    steps.extend(legacy_mode(6, "default"));
    let prompt_id = if restores {
        steps.extend([
            set(7, "model", reported),
            response(7, &json!({"configOptions":options(reported)})),
        ]);
        8
    } else {
        7
    };
    steps.extend([prompt(prompt_id, "More."), completed(prompt_id)]);
    write_plan(directory.path(), &steps);
    let (engine, mut events) = start(config(directory.path())).unwrap();
    let _ = engine.send(Command::StartThread {
        choice: ModelChoice {
            model: Some("deep".into()),
            reasoning_level: None,
        },
        initial_prompt: None,
        request: RequestId(1),
        driver: DriverSpec::Antigravity,
        parent: None,
        working_directory: Some(directory.path().to_str().unwrap().into()),
        permission_mode: PermissionMode::Ask,
    });
    let thread = loop {
        if let EngineEvent::ThreadStarted { thread, .. } = next(&mut events).await {
            break thread.id;
        }
    };
    let mut replay = Replay {
        engine,
        events,
        thread,
        next_seq: Seq::FIRST,
        directory,
    };
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    replay
        .engine
        .send(Command::SetModelChoice {
            thread: replay.thread.clone(),
            choice: ModelChoice::default(),
            request: None,
        })
        .unwrap();
    replay.prompt("More.");
    let events = replay.until_end().await;
    assert_eq!(end(&events, StopReason::Completed), None);
    assert_eq!(
        events.contains(&ThreadEvent::ThreadModelReported {
            model: reported.into()
        }),
        restores
    );
    let refusal = ThreadEvent::ModelChoiceRefused {
        model: None,
        reasoning_level: None,
        reason: ModelChoiceRefusal::Unsupported,
    };
    assert_eq!(events.contains(&refusal), !restores);
}

#[tokio::test]
async fn gap_explicit_reasoning_is_reapplied_after_switching_models() {
    let configuration = |model: &str, reasoning: &str| {
        let mut values = options(model);
        values[1]["currentValue"] = json!(reasoning);
        json!({"configOptions": values})
    };
    let mut replay = Replay::start(|dir| {
        let mut initial = configuration("fast", "medium");
        initial["sessionId"] = json!(SESSION);
        initial["modes"] = json!({"currentModeId":"default","availableModes":[{"id":"default"}]});
        [
            initialize(),
            recording("initialize"),
            create(dir),
            response(2, &initial),
        ]
        .into_iter()
        .chain(legacy_mode(3, "default"))
        .chain([
            set(4, "effort", "low"),
            response(4, &configuration("fast", "low")),
            prompt(5, PROMPT),
            completed(5),
        ])
        .chain(legacy_mode(6, "default"))
        .chain([
            set(7, "model", "deep"),
            response(7, &configuration("deep", "medium")),
            set(8, "effort", "low"),
            response(8, &configuration("deep", "low")),
            prompt(9, "More."),
            completed(9),
        ])
        .collect()
    })
    .await;
    for (model, text) in [("fast", PROMPT), ("deep", "More.")] {
        replay
            .engine
            .send(Command::SetModelChoice {
                thread: replay.thread.clone(),
                choice: ModelChoice {
                    model: Some(model.into()),
                    reasoning_level: Some("low".into()),
                },
                request: None,
            })
            .unwrap();
        replay.prompt(text);
        assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    }
}

#[tokio::test]
async fn a_legacy_model_offer_is_selectable_through_its_own_setter() {
    let mut replay = Replay::start(|dir| {
        [
        initialize(), recording("initialize"), create(dir),
        response(2, &json!({"sessionId":SESSION,
            "modes":{"currentModeId":"default","availableModes":[{"id":"default"}]},
            "models":{"currentModelId":"fast","availableModels":[
                {"modelId":"fast","name":"Fast"},{"modelId":"deep-high","name":"Deep High"}]}
        })),
    ].into_iter().chain(legacy_mode(3, "default"))
        .chain([
            expect(4, "session/set_model", &json!({"sessionId":SESSION,"modelId":"deep-high"})),
            response(4, &json!({})),
            prompt(5, PROMPT),
            completed(5),
        ]).collect()
    })
    .await;
    replay
        .engine
        .send(Command::SetModelChoice {
            thread: replay.thread.clone(),
            choice: ModelChoice {
                model: Some("deep-high".into()),
                reasoning_level: None,
            },
            request: None,
        })
        .unwrap();
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(end(&events, StopReason::Completed), None);
    assert!(events.contains(&ThreadEvent::ThreadModelReported {
        model: "deep-high".into()
    }));
}
