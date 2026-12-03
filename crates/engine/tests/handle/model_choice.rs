//! The harness catalogue and the model choice through the engine handle, on
//! the scripted driver's demo catalogue.

use avcode_events::{
    CatalogueKey, Harness, HarnessCatalogue, ModelChoice, ModelChoiceRefusal, ThreadSummary,
};

use super::*;

fn choice(model: Option<&str>, level: Option<&str>) -> ModelChoice {
    ModelChoice {
        model: model.map(str::to_owned),
        reasoning_level: level.map(str::to_owned),
    }
}

async fn catalogues(
    engine: &avcode_engine::Engine,
    events: &mut EngineEvents,
) -> Vec<HarnessCatalogue> {
    let _ = engine.send(Command::ListHarnessCatalogues {
        request: RequestId(90),
    });
    loop {
        if let EngineEvent::HarnessCatalogues {
            request,
            catalogues,
        } = next(events).await
        {
            assert_eq!(request, RequestId(90));
            return catalogues;
        }
    }
}

async fn start_with(
    engine: &avcode_engine::Engine,
    events: &mut EngineEvents,
    chosen: ModelChoice,
) -> ThreadId {
    let _ = engine.send(Command::StartThread {
        choice: chosen,
        initial_prompt: None,
        request: RequestId(1),
        driver: scripted(MARKDOWN_TOUR),
        parent: None,
        working_directory: None,
        permission_mode: PermissionMode::default(),
    });
    match next(events).await {
        EngineEvent::ThreadStarted { thread, .. } => thread.id,
        other => panic!("expected the thread to start, got {other:?}"),
    }
}

async fn entry(events: &mut EngineEvents) -> ThreadEvent {
    loop {
        if let EngineEvent::Thread { entry, .. } = next(events).await {
            return entry.event;
        }
    }
}

fn prompt(engine: &avcode_engine::Engine, thread: &ThreadId) {
    let _ = engine.send(Command::SendPrompt {
        thread: thread.clone(),
        text: "Go".into(),
        request: None,
    });
}

/// The events a turn opens with before the script plays.
fn reports(entries: &[ThreadLogEntry]) -> Vec<ThreadEvent> {
    events_of(entries)
        .into_iter()
        .filter(|event| {
            matches!(
                event,
                ThreadEvent::ThreadModelReported { .. }
                    | ThreadEvent::ReasoningLevelReported { .. }
                    | ThreadEvent::ModelChoiceRefused { .. }
            )
        })
        .collect()
}

#[tokio::test]
async fn the_app_reads_the_scripted_demo_and_the_prepared_catalogues() {
    let (engine, mut events) = start(EngineConfig::default().script_delay_factor(0.0)).unwrap();
    let listed = catalogues(&engine, &mut events).await;
    let keys: Vec<_> = listed.iter().map(|catalogue| catalogue.key).collect();
    assert_eq!(
        keys,
        [
            CatalogueKey::Prepared {
                harness: Harness::ClaudeCode
            },
            CatalogueKey::Prepared {
                harness: Harness::Codex
            },
            CatalogueKey::Prepared {
                harness: Harness::Antigravity
            },
            CatalogueKey::Scripted,
        ]
    );
    let demo = &listed[3];
    assert_eq!(demo.models.len(), 3);
    assert_eq!(demo.reasoning_levels.len(), 4);
    assert_eq!(demo.default_model.as_deref(), Some("prepared-balanced"));
    assert_eq!(demo.levels_for(Some("prepared-quick")).len(), 2);
}

#[tokio::test]
async fn a_thread_starts_on_a_choice_and_changes_it_for_the_next_turn() {
    let (engine, mut events) = start(EngineConfig::default().script_delay_factor(0.0)).unwrap();
    let thread = start_with(
        &engine,
        &mut events,
        choice(Some("prepared-deep"), Some("max")),
    )
    .await;
    assert!(matches!(
        entry(&mut events).await,
        ThreadEvent::PermissionModeChanged { .. }
    ));
    assert_eq!(
        entry(&mut events).await,
        ThreadEvent::ModelChoiceChanged {
            choice: choice(Some("prepared-deep"), Some("max"))
        }
    );
    prompt(&engine, &thread);
    let first = until_turn_end(&mut events, &thread).await;
    assert_eq!(
        reports(&first),
        [
            ThreadEvent::ThreadModelReported {
                model: "prepared-deep".into()
            },
            ThreadEvent::ReasoningLevelReported {
                level: "max".into()
            },
        ]
    );

    let _ = engine.send(Command::SetModelChoice {
        thread: thread.clone(),
        choice: choice(Some("prepared-quick"), Some("max")),
        request: Some(RequestId(5)),
    });
    assert_eq!(
        entry(&mut events).await,
        ThreadEvent::ModelChoiceChanged {
            choice: choice(Some("prepared-quick"), Some("max"))
        }
    );
    prompt(&engine, &thread);
    let second = until_turn_end(&mut events, &thread).await;
    assert_eq!(
        reports(&second),
        [
            ThreadEvent::ThreadModelReported {
                model: "prepared-quick".into()
            },
            ThreadEvent::ModelChoiceRefused {
                model: None,
                reasoning_level: Some("max".into()),
                reason: ModelChoiceRefusal::Refused,
            },
            ThreadEvent::ReasoningLevelReported {
                level: "low".into()
            },
        ]
    );
    assert!(matches!(
        second.last().map(|entry| &entry.event),
        Some(ThreadEvent::TurnEnd {
            reason: StopReason::Completed,
            ..
        })
    ));

    let _ = engine.send(Command::ListThreads {
        request: RequestId(9),
        include_archived: false,
    });
    let summary: ThreadSummary = loop {
        if let EngineEvent::ThreadList { threads, .. } = next(&mut events).await {
            break threads
                .into_iter()
                .find(|summary| summary.info.id == thread)
                .unwrap();
        }
    };
    assert_eq!(
        summary.model_choice,
        choice(Some("prepared-quick"), Some("max"))
    );
    assert_eq!(summary.model.as_deref(), Some("prepared-quick"));
    assert_eq!(summary.reasoning_level.as_deref(), Some("low"));
}

#[tokio::test]
async fn an_unusable_id_is_rejected_and_the_same_choice_writes_nothing() {
    let (engine, mut events) = start(EngineConfig::default().script_delay_factor(0.0)).unwrap();
    let thread = start_with(&engine, &mut events, ModelChoice::default()).await;
    assert!(matches!(
        entry(&mut events).await,
        ThreadEvent::PermissionModeChanged { .. }
    ));
    let _ = engine.send(Command::SetModelChoice {
        thread: thread.clone(),
        choice: choice(Some("bad\nid"), None),
        request: Some(RequestId(3)),
    });
    let EngineEvent::CommandRejected { kind, request, .. } = next(&mut events).await else {
        panic!("expected a rejection");
    };
    assert_eq!(kind, RejectionKind::ModelChoiceInvalid);
    assert_eq!(request, Some(RequestId(3)));

    // A blank id is the harness default, which the thread already has.
    let _ = engine.send(Command::SetModelChoice {
        thread: thread.clone(),
        choice: choice(Some("  "), None),
        request: Some(RequestId(4)),
    });
    assert_eq!(
        next(&mut events).await,
        EngineEvent::ModelChoiceAccepted {
            thread: thread.clone(),
            request: RequestId(4),
        }
    );
    prompt(&engine, &thread);
    let turn = until_turn_end(&mut events, &thread).await;
    assert!(matches!(turn[0].event, ThreadEvent::UserMessage { .. }));
    assert!(reports(&turn).is_empty());
}

#[tokio::test]
async fn a_saved_choice_is_honoured_after_a_restart() {
    let directory = tempfile::tempdir().unwrap();
    let config = || {
        EngineConfig::default()
            .database_path(directory.path().join("threads.sqlite"))
            .script_delay_factor(0.0)
    };
    let thread = {
        let (engine, mut events) = start(config()).unwrap();
        start_with(&engine, &mut events, choice(Some("retired"), None)).await
    };
    let (engine, mut events) = start(config()).unwrap();
    prompt(&engine, &thread);
    let turn = until_turn_end(&mut events, &thread).await;
    assert_eq!(
        reports(&turn),
        [
            ThreadEvent::ModelChoiceRefused {
                model: Some("retired".into()),
                reasoning_level: None,
                reason: ModelChoiceRefusal::UnknownValue,
            },
            ThreadEvent::ThreadModelReported {
                model: "prepared-balanced".into()
            },
            ThreadEvent::ReasoningLevelReported {
                level: "medium".into()
            },
        ]
    );
}
