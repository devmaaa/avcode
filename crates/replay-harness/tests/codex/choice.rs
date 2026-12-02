//! The harness catalogue from `model/list` and the model choice on
//! `turn/start`.
//!
//! Built from the app-server v2 schema (`ModelListParams`, `ModelListResponse`,
//! `Model`, `TurnStartParams`, `ThreadStartResponse`); no recorded session
//! contains these messages yet. Confirm each against Codex at the first real
//! run, including how Codex refuses an unknown model or effort.

use avcode_events::{CatalogueKey, Harness, HarnessCatalogue, ModelChoice, ModelChoiceRefusal};

use super::*;

/// The `model/list` request and a one-page reply with two models.
pub(super) fn model_list(id: u64) -> Vec<Value> {
    vec![
        expect("model/list", id, json!({"includeHidden": false})),
        frame(&json!({"id": id, "result": {"nextCursor": null, "data": [
            {"id": "large", "model": "large", "displayName": "Large", "description": "Deep work",
             "hidden": false, "isDefault": true, "defaultReasoningEffort": "medium",
             "supportedReasoningEfforts": [
                {"reasoningEffort": "low", "description": "Quick"},
                {"reasoningEffort": "medium", "description": "Balanced"},
                {"reasoningEffort": "high", "description": "Thorough"}
             ]},
            {"id": "mini", "model": "mini", "displayName": "Mini", "description": "Small tasks",
             "hidden": false, "isDefault": false, "defaultReasoningEffort": "low",
             "supportedReasoningEfforts": [{"reasoningEffort": "low", "description": "Quick"}]}
        ]}})),
    ]
}

fn chosen(model: &str, effort: &str) -> ModelChoice {
    ModelChoice {
        model: Some(model.into()),
        reasoning_level: Some(effort.into()),
    }
}

fn launch(directory: &Path, version: Option<&str>) -> (Engine, EngineEvents) {
    let mut codex = CodexConfig::new(env!("CARGO_BIN_EXE_avcode-replay-harness"));
    if let Some(version) = version {
        codex = codex.harness_version(version);
    }
    start(
        EngineConfig::default()
            .database_path(directory.join("threads.sqlite"))
            .codex(codex)
            .cancel_grace(Duration::from_secs(2)),
    )
    .unwrap()
}

async fn start_with(
    engine: &Engine,
    events: &mut EngineEvents,
    folder: &Path,
    choice: ModelChoice,
) -> ThreadId {
    let _ = engine.send(Command::StartThread {
        choice,
        initial_prompt: None,
        request: RequestId(1),
        driver: DriverSpec::Codex,
        parent: None,
        working_directory: Some(folder.to_str().unwrap().to_owned()),
        permission_mode: PermissionMode::Ask,
    });
    loop {
        if let EngineEvent::ThreadStarted { thread, .. } = next(events).await {
            return thread.id;
        }
    }
}

fn chosen_turn(id: u64, choice: &ModelChoice) -> Value {
    let mut step = turn(id, PROMPT);
    if let Some(model) = &choice.model {
        step["expect"]["params"]["model"] = json!(model);
    }
    if let Some(effort) = &choice.reasoning_level {
        step["expect"]["params"]["effort"] = json!(effort);
    }
    step
}

async fn listed(engine: &Engine, events: &mut EngineEvents) -> Vec<HarnessCatalogue> {
    let _ = engine.send(Command::ListHarnessCatalogues {
        request: RequestId(50),
    });
    loop {
        if let EngineEvent::HarnessCatalogues { catalogues, .. } = next(events).await {
            return catalogues;
        }
    }
}

fn codex_catalogue(catalogues: &[HarnessCatalogue]) -> Option<&HarnessCatalogue> {
    catalogues.iter().find(|catalogue| {
        catalogue.key
            == CatalogueKey::Harness {
                harness: Harness::Codex,
            }
    })
}

#[tokio::test]
async fn a_declared_release_lists_models_once_and_a_choice_rides_on_turn_start() {
    let directory = tempfile::tempdir().unwrap();
    let choice = chosen("mini", "low");
    let (_, answer) = split("answer.ndjson", "turn/started", false);
    let mut steps = handshake();
    steps.extend(model_list(2));
    steps.extend(open_at(3, "workspace-write", "untrusted", "user", None));
    steps.extend([chosen_turn(4, &choice), turn_reply(4, "turn-1"), answer]);
    write_plan(directory.path(), &steps);
    let (engine, mut events) = launch(directory.path(), Some("0.171.0"));
    let thread = start_with(&engine, &mut events, directory.path(), choice.clone()).await;
    let mut replay = Replay {
        engine,
        events,
        thread,
        seq: Seq::FIRST,
        directory,
        catalogues: Vec::new(),
    };
    assert_eq!(
        replay.event().await,
        ThreadEvent::PermissionModeChanged {
            requested: PermissionMode::Ask,
            effective: PermissionMode::Ask,
            cause: avcode_events::PermissionModeCause::Person,
        }
    );
    assert_eq!(
        replay.event().await,
        ThreadEvent::ModelChoiceChanged {
            choice: choice.clone()
        }
    );
    replay.prompt(PROMPT);
    let turn = replay.until_end().await;
    assert_eq!(end(&turn, StopReason::Completed), None);
    assert!(!turn.iter().any(|event| matches!(event,
        ThreadEvent::ThreadModelReported { model } if model == "mini"
    )));
    assert!(!turn.iter().any(|event| matches!(event,
        ThreadEvent::ReasoningLevelReported { level } if level == "low"
    )));
    let [catalogue] = replay.catalogues.as_slice() else {
        panic!("expected one reported catalogue");
    };
    assert_eq!(catalogue.harness_version.as_deref(), Some("0.171.0"));
    assert_eq!(catalogue.models.len(), 2);
    assert_eq!(catalogue.levels_for(Some("mini")).len(), 1);

    // The saved catalogue answers the next engine, which does not ask again.
    let Replay {
        engine, directory, ..
    } = replay;
    drop(engine);
    let mut steps = handshake();
    steps.extend(open_at(2, "workspace-write", "untrusted", "user", None));
    write_plan(directory.path(), &steps);
    let (engine, mut events) = launch(directory.path(), Some("0.171.0"));
    let saved = listed(&engine, &mut events).await;
    assert_eq!(codex_catalogue(&saved), Some(catalogue));
}

#[tokio::test]
async fn a_refused_choice_is_recorded_and_the_turn_starts_without_it() {
    let directory = tempfile::tempdir().unwrap();
    let choice = chosen("retired", "ultra");
    let (_, answer) = split("answer.ndjson", "turn/started", false);
    let mut steps = handshake();
    steps.extend(open("workspace-write", "untrusted", "user", None));
    steps.extend([
        chosen_turn(3, &choice),
        frame(&json!({"id": 3, "error": {"code": -32600, "message": "unknown model"}})),
        turn(4, PROMPT),
        turn_reply(4, "turn-1"),
        answer,
    ]);
    write_plan(directory.path(), &steps);
    let (engine, mut events) = launch(directory.path(), None);
    let thread = start_with(&engine, &mut events, directory.path(), choice).await;
    let mut replay = Replay {
        engine,
        events,
        thread,
        seq: Seq::FIRST,
        directory,
        catalogues: Vec::new(),
    };
    // The mode entry, then the choice.
    replay.event().await;
    assert!(matches!(
        replay.event().await,
        ThreadEvent::ModelChoiceChanged { .. }
    ));
    replay.prompt(PROMPT);
    let turn = replay.until_end().await;
    assert_eq!(end(&turn, StopReason::Completed), None);
    assert_eq!(text(&turn), "Hello, world.");
    assert!(turn.contains(&ThreadEvent::ModelChoiceRefused {
        model: Some("retired".into()),
        reasoning_level: Some("ultra".into()),
        reason: ModelChoiceRefusal::Refused,
    }));
    // An explicit executable without a declared release is not asked.
    assert!(replay.catalogues.is_empty());
}

#[tokio::test]
async fn only_a_pre_start_choice_rejection_can_retry_the_prompt() {
    // Synthetic v2 errors and early turn notifications.
    for (error, started) in [
        (
            json!({"code":-32600,"message":"other","data":{"codexErrorInfo":"unauthorized"}}),
            false,
        ),
        (json!({"code":-32600,"message":"unknown model"}), true),
        (json!({"code":-32603,"message":"busy"}), false),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let choice = chosen("retired", "ultra");
        let mut steps = handshake();
        steps.extend(open("workspace-write", "untrusted", "user", None));
        steps.push(chosen_turn(3, &choice));
        if started {
            steps.push(frame(&json!({"method":"turn/started","params":{
                "threadId":"codex-thread","turn":{"id":"turn-1","rootTurnId":"{{root-3}}","status":"inProgress"}
            }})));
            steps.push(frame(&json!({"method":"item/agentMessage/delta","params":{
                "threadId":"codex-thread","turnId":"turn-1","itemId":"answer","delta":"Owned text."
            }})));
        }
        steps.extend([
            frame(&json!({"id":3,"error":error})),
            turn(4, PROMPT),
            turn_reply(4, "turn-1"),
            turn_end("turn-1", "completed"),
        ]);
        write_plan(directory.path(), &steps);
        let (engine, mut events) = launch(directory.path(), None);
        let thread = start_with(&engine, &mut events, directory.path(), choice).await;
        let mut replay = Replay {
            engine,
            events,
            thread,
            seq: Seq::FIRST,
            directory,
            catalogues: Vec::new(),
        };
        replay.prompt(PROMPT);
        let events = replay.until_end().await;
        assert!(end(&events, StopReason::Failed).is_some());
        assert_eq!(text(&events), if started { "Owned text." } else { "" });
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, ThreadEvent::ModelChoiceRefused { .. }))
        );
    }
}

#[tokio::test]
async fn a_repeated_catalogue_cursor_keeps_the_first_page_and_opens_the_turn() {
    // Synthetic app-server model/list pagination.
    let directory = tempfile::tempdir().unwrap();
    let mut steps = handshake();
    let [request, page] = model_list(2).try_into().unwrap();
    let mut page: Value = serde_json::from_str(page["stdout"].as_str().unwrap()).unwrap();
    page["result"]["nextCursor"] = json!("same");
    steps.extend([request, frame(&page)]);
    steps.push(expect(
        "model/list",
        3,
        json!({"includeHidden":false,"cursor":"same"}),
    ));
    steps.push(frame(
        &json!({"id":3,"result":{"nextCursor":"same","data":[]}}),
    ));
    steps.extend(open_at(4, "workspace-write", "untrusted", "user", None));
    steps.extend([
        turn(5, PROMPT),
        turn_reply(5, "turn-1"),
        turn_end("turn-1", "completed"),
    ]);
    write_plan(directory.path(), &steps);
    let (engine, mut events) = launch(directory.path(), Some("0.171.0"));
    let thread = start_with(
        &engine,
        &mut events,
        directory.path(),
        ModelChoice::default(),
    )
    .await;
    let mut replay = Replay {
        engine,
        events,
        thread,
        seq: Seq::FIRST,
        directory,
        catalogues: Vec::new(),
    };
    replay.prompt(PROMPT);
    let log = replay.until_end().await;
    assert_eq!(end(&log, StopReason::Completed), None);
    assert_eq!(replay.catalogues[0].models.len(), 2);
}

#[tokio::test]
async fn a_warm_codex_thread_restores_its_reported_defaults() {
    assert_warm_default("large", true).await;
}

#[tokio::test]
async fn clearing_a_codex_choice_never_echoes_an_overlong_reported_default() {
    assert_warm_default(&format!("{}x", "é".repeat(100)), false).await;
}

async fn assert_warm_default(reported: &str, restores: bool) {
    // ThreadStartResponse baseline settings and turn/start overrides from v2.
    let directory = tempfile::tempdir().unwrap();
    let chosen = chosen("mini", "low");
    let default = ModelChoice {
        model: restores.then(|| reported.to_owned()),
        reasoning_level: restores.then(|| "medium".into()),
    };
    let [open, reply] = open("workspace-write", "untrusted", "user", None)
        .try_into()
        .unwrap();
    let mut reply: Value = serde_json::from_str(reply["stdout"].as_str().unwrap()).unwrap();
    reply["result"]["model"] = json!(reported);
    reply["result"]["reasoningEffort"] = json!("medium");
    let mut steps = handshake();
    steps.extend([
        open,
        frame(&reply),
        chosen_turn(3, &chosen),
        turn_reply(3, "turn-1"),
        turn_end("turn-1", "completed"),
        chosen_turn(4, &default),
        turn_reply(4, "turn-2"),
        turn_end("turn-2", "completed"),
    ]);
    write_plan(directory.path(), &steps);
    let (engine, mut events) = launch(directory.path(), None);
    let thread = start_with(&engine, &mut events, directory.path(), chosen).await;
    let mut replay = Replay {
        engine,
        events,
        thread,
        seq: Seq::FIRST,
        directory,
        catalogues: Vec::new(),
    };
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(end(&events, StopReason::Completed), None);
    assert!(events.contains(&ThreadEvent::ThreadModelReported {
        model: reported.into()
    }));
    replay
        .engine
        .send(Command::SetModelChoice {
            thread: replay.thread.clone(),
            choice: ModelChoice::default(),
            request: None,
        })
        .unwrap();
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(end(&events, StopReason::Completed), None);
    let refusal = ThreadEvent::ModelChoiceRefused {
        model: None,
        reasoning_level: None,
        reason: ModelChoiceRefusal::Unsupported,
    };
    assert_eq!(events.contains(&refusal), !restores);
}

#[tokio::test]
async fn clearing_reasoning_on_the_selected_nondefault_model_uses_its_catalogue_default() {
    let directory = tempfile::tempdir().unwrap();
    let chosen = chosen("mini", "high");
    let cleared = ModelChoice {
        model: chosen.model.clone(),
        reasoning_level: None,
    };
    let mut steps = handshake();
    steps.extend(model_list(2));
    let [open, reply] = open_at(3, "workspace-write", "untrusted", "user", None)
        .try_into()
        .unwrap();
    let mut reply: Value = serde_json::from_str(reply["stdout"].as_str().unwrap()).unwrap();
    reply["result"]["model"] = json!("large");
    reply["result"]["reasoningEffort"] = json!("medium");
    steps.extend([
        open,
        frame(&reply),
        chosen_turn(4, &chosen),
        turn_reply(4, "turn-1"),
        turn_end("turn-1", "completed"),
        chosen_turn(
            5,
            &ModelChoice {
                model: cleared.model.clone(),
                reasoning_level: Some("low".into()),
            },
        ),
        turn_reply(5, "turn-2"),
        turn_end("turn-2", "completed"),
    ]);
    write_plan(directory.path(), &steps);
    let (engine, mut events) = launch(directory.path(), Some("0.171.0"));
    let thread = start_with(&engine, &mut events, directory.path(), chosen).await;
    let mut replay = Replay {
        engine,
        events,
        thread,
        seq: Seq::FIRST,
        directory,
        catalogues: Vec::new(),
    };
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    replay
        .engine
        .send(Command::SetModelChoice {
            thread: replay.thread.clone(),
            choice: cleared,
            request: None,
        })
        .unwrap();
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn an_incomplete_catalogue_is_visible_but_a_later_connection_refreshes_it() {
    let directory = tempfile::tempdir().unwrap();
    let [request, first_page] = model_list(2).try_into().unwrap();
    let mut first: Value = serde_json::from_str(first_page["stdout"].as_str().unwrap()).unwrap();
    first["result"]["nextCursor"] = json!("next");
    first["result"]["data"].as_array_mut().unwrap().truncate(1);
    let mut partial = handshake();
    partial.extend([
        request,
        frame(&first),
        expect(
            "model/list",
            3,
            json!({"includeHidden":false,"cursor":"next"}),
        ),
        frame(&json!({"id":3,"error":{"code":-32603,"message":"page unavailable"}})),
    ]);
    partial.extend(open_at(4, "workspace-write", "untrusted", "user", None));
    partial.extend([
        turn(5, PROMPT),
        turn_reply(5, "turn-1"),
        turn_end("turn-1", "completed"),
    ]);
    write_plan(directory.path(), &partial);
    let (engine, mut events) = launch(directory.path(), Some("0.171.0"));
    let thread = start_with(
        &engine,
        &mut events,
        directory.path(),
        ModelChoice::default(),
    )
    .await;
    let mut replay = Replay {
        engine,
        events,
        thread,
        seq: Seq::FIRST,
        directory,
        catalogues: Vec::new(),
    };
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    assert_eq!(
        codex_catalogue(&listed(&replay.engine, &mut replay.events).await)
            .unwrap()
            .models
            .len(),
        1
    );

    let mut complete = handshake();
    complete.extend(model_list(2));
    complete.extend(open_at(3, "workspace-write", "untrusted", "user", None));
    complete.extend([
        turn(4, PROMPT),
        turn_reply(4, "turn-new"),
        turn_end("turn-new", "completed"),
    ]);
    write_plan(replay.directory.path(), &complete);
    replay.thread = start_with(
        &replay.engine,
        &mut replay.events,
        replay.directory.path(),
        ModelChoice::default(),
    )
    .await;
    replay.seq = Seq::FIRST;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    assert_eq!(
        codex_catalogue(&listed(&replay.engine, &mut replay.events).await)
            .unwrap()
            .models
            .len(),
        2
    );
}
