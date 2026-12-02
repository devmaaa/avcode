//! The catalogue Claude Code lists in its initialize reply, and the model
//! choice passed through `set_model` and `apply_flag_settings`.
//!
//! The initialize reply is recorded (`initialize-models.ndjson`). The
//! `set_model` and `apply_flag_settings` exchanges are built from the Agent
//! SDK's control protocol, which documents both requests and the `error_code`
//! of a refused model; no recorded session contains them yet. Confirm both at
//! the first real run.

use avcode_events::{CatalogueKey, Harness, ModelChoice, ModelChoiceRefusal};

use super::*;

fn handshake(choice_steps: &[Value]) -> Vec<Value> {
    let mut steps = vec![
        json!({ "expect": {
            "type": "control_request", "request_id": "avcode-initialize",
            "request": { "subtype": "initialize", "hooks": null },
        } }),
        emit("initialize-models.ndjson"),
        write("session.id", "{{session}}"),
    ];
    steps.extend_from_slice(choice_steps);
    steps.extend([message(PROMPT), started("prompt"), emit("read.ndjson")]);
    steps
}

fn set_model(model: &str, answer: Value) -> [Value; 2] {
    [
        json!({ "expect": {
            "type": "control_request", "request_id": "avcode-set-choice-{{model}}",
            "request": { "subtype": "set_model", "model": model },
        } }),
        reply("{{model}}", answer),
    ]
}

fn set_effort(level: &str, answer: Value) -> [Value; 2] {
    [
        json!({ "expect": {
            "type": "control_request", "request_id": "avcode-set-choice-{{effort}}",
            "request": { "subtype": "apply_flag_settings", "settings": { "effortLevel": level } },
        } }),
        reply("{{effort}}", answer),
    ]
}

fn reply(capture: &str, mut answer: Value) -> Value {
    answer["request_id"] = json!(format!("avcode-set-choice-{capture}"));
    frame(&json!({ "type": "control_response", "response": answer }))
}

async fn run(choice: ModelChoice, steps: Vec<Value>) -> (Vec<ThreadEvent>, Vec<EngineEvent>) {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("replay.json"),
        plan(&args(None), &steps).to_string(),
    )
    .unwrap();
    let config =
        ClaudeConfig::new(env!("CARGO_BIN_EXE_avcode-replay-harness")).harness_version("2.1.322");
    let (engine, mut events) = start(EngineConfig::default().claude(config)).unwrap();
    let _ = engine.send(Command::StartThread {
        choice,
        initial_prompt: Some(PROMPT.into()),
        request: RequestId(1),
        driver: DriverSpec::Claude,
        parent: None,
        working_directory: Some(directory.path().to_str().unwrap().into()),
        permission_mode: PermissionMode::Ask,
    });
    let mut thread = Vec::new();
    let mut other = Vec::new();
    loop {
        match next(&mut events).await {
            EngineEvent::Thread { entry, .. } => {
                let ended = matches!(entry.event, ThreadEvent::TurnEnd { .. });
                thread.push(entry.event);
                if ended {
                    return (thread, other);
                }
            }
            event => other.push(event),
        }
    }
}

#[tokio::test]
async fn the_initialize_reply_reports_the_catalogue_and_a_choice_is_applied() {
    let choice = ModelChoice {
        model: Some("sonnet".into()),
        reasoning_level: Some("max".into()),
    };
    let mut steps = Vec::new();
    steps.extend(set_model(
        "sonnet",
        json!({ "subtype": "success", "response": {} }),
    ));
    steps.extend(set_effort(
        "max",
        json!({ "subtype": "success", "response": {} }),
    ));
    let (thread, other) = run(choice.clone(), handshake(&steps)).await;
    assert_eq!(thread[1], ThreadEvent::ModelChoiceChanged { choice });
    assert!(thread.contains(&ThreadEvent::ReasoningLevelReported {
        level: "max".into()
    }));
    assert!(
        !thread
            .iter()
            .any(|event| matches!(event, ThreadEvent::ModelChoiceRefused { .. }))
    );
    let Some(ThreadEvent::TurnEnd { reason, .. }) = thread.last() else {
        panic!("expected a turn end");
    };
    assert_eq!(*reason, StopReason::Completed);

    let catalogue = other
        .iter()
        .find_map(|event| match event {
            EngineEvent::HarnessCatalogueChanged { catalogue } => Some(catalogue),
            _ => None,
        })
        .expect("the initialize reply reports a catalogue");
    assert_eq!(
        catalogue.key,
        CatalogueKey::Harness {
            harness: Harness::ClaudeCode
        }
    );
    assert_eq!(catalogue.harness_version.as_deref(), Some("2.1.322"));
    assert_eq!(catalogue.default_model.as_deref(), Some("default"));
    assert_eq!(catalogue.models.len(), 3);
    assert_eq!(catalogue.levels_for(Some("sonnet")).len(), 5);
    assert!(
        catalogue
            .levels_for(Some("claude-haiku-4-5-20251001"))
            .is_empty()
    );
}

#[tokio::test]
async fn a_refused_model_and_level_leave_the_turn_running() {
    let choice = ModelChoice {
        model: Some("retired".into()),
        reasoning_level: Some("ultra".into()),
    };
    let refused = |code: &str| json!({ "subtype": "error", "error": "Refused by the harness.", "error_code": code });
    let mut steps = Vec::new();
    steps.extend(set_model("retired", refused("not_found")));
    steps.extend(set_effort("ultra", refused("invalid_value")));
    let (thread, _) = run(choice, handshake(&steps)).await;
    assert!(thread.contains(&ThreadEvent::ModelChoiceRefused {
        model: Some("retired".into()),
        reasoning_level: None,
        reason: ModelChoiceRefusal::UnknownValue,
    }));
    assert!(thread.contains(&ThreadEvent::ModelChoiceRefused {
        model: None,
        reasoning_level: Some("ultra".into()),
        reason: ModelChoiceRefusal::Refused,
    }));
    assert_eq!(text(&thread), "The file contains a short greeting.");
    let Some(ThreadEvent::TurnEnd { reason, .. }) = thread.last() else {
        panic!("expected a turn end");
    };
    assert_eq!(*reason, StopReason::Completed);
}

#[tokio::test]
async fn clearing_the_level_records_that_the_previous_level_is_unknown() {
    let [pin, pinned] = set_effort("max", json!({"subtype":"success","response":{}}));
    let mut replay = Replay::start(&[
        pin,
        pinned,
        message(PROMPT),
        started("prompt"),
        modes::success(),
        json!({"expect":{"type":"control_request","request_id":"avcode-set-choice-{{clearEffort}}",
            "request":{"subtype":"apply_flag_settings","settings":{"effortLevel":null}}
        }}),
        reply(
            "{{clearEffort}}",
            json!({"subtype":"success","response":{}}),
        ),
        offer("Use the default.", "second"),
        started("second"),
        modes::success(),
    ])
    .await;
    replay
        .engine
        .send(Command::SetModelChoice {
            thread: replay.thread.clone(),
            choice: ModelChoice {
                model: None,
                reasoning_level: Some("max".into()),
            },
            request: None,
        })
        .unwrap();
    replay.prompt(PROMPT);
    assert!(
        replay
            .until_end()
            .await
            .contains(&ThreadEvent::ReasoningLevelReported {
                level: "max".into(),
            })
    );
    replay
        .engine
        .send(Command::SetModelChoice {
            thread: replay.thread.clone(),
            choice: ModelChoice::default(),
            request: None,
        })
        .unwrap();
    replay.prompt("Use the default.");
    assert!(
        replay
            .until_end()
            .await
            .contains(&ThreadEvent::ReasoningLevelCleared)
    );
}
