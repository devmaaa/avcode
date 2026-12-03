use std::time::Duration;

use avcode_events::{
    Command, DriverSpec, EngineEvent, NativeSubagentItem, PermissionMode, PermissionOptionId,
    PermissionOutcome, RequestId, StopReason, SubagentStatus, ThreadEvent, ToolStatus,
};

use crate::{Engine, EngineConfig, EngineEvents, start};

async fn next(events: &mut EngineEvents) -> EngineEvent {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let event = events.recv().await;
            if !matches!(event, Some(EngineEvent::ThreadSummaryChanged { .. })) {
                break event;
            }
        }
    })
    .await
    .expect("an engine event in time")
    .expect("engine is running")
}

async fn prompted(script: &str) -> (Engine, EngineEvents, avcode_events::ThreadId) {
    let (engine, mut events) = start(EngineConfig::default().script_delay_factor(0.)).unwrap();
    let _ = engine.send(Command::StartThread {
        choice: Default::default(),
        initial_prompt: None,
        request: RequestId(1),
        driver: DriverSpec::Scripted {
            script: script.into(),
        },
        parent: None,
        working_directory: None,
        permission_mode: PermissionMode::default(),
    });
    let EngineEvent::ThreadStarted { thread, .. } = next(&mut events).await else {
        panic!("expected the scripted thread to start");
    };
    let _ = engine.send(Command::SendPrompt {
        request: None,
        thread: thread.id.clone(),
        text: "Play the example".into(),
    });
    (engine, events, thread.id)
}

#[tokio::test]
async fn permission_branches_replay_the_chosen_result() {
    for (choice, status, sentence) in [
        ("allow", ToolStatus::Completed, "Wrote"),
        ("reject", ToolStatus::Failed, "The file was left"),
    ] {
        let (engine, mut events, thread) = prompted("permission").await;
        let mut live = Vec::new();
        loop {
            let EngineEvent::Thread { entry, .. } = next(&mut events).await else {
                panic!("expected a thread event");
            };
            match &entry.event {
                ThreadEvent::PermissionRequest { id, .. } => {
                    assert!(
                        events.try_recv().is_none_or(|event| matches!(
                            event,
                            EngineEvent::ThreadSummaryChanged { .. }
                        )),
                        "the script waits for the choice"
                    );
                    let _ = engine.answer_fixture_permission(Command::AnswerPermission {
                        reviewed_through: None,
                        request: None,
                        thread: thread.clone(),
                        id: id.clone(),
                        outcome: PermissionOutcome::Selected {
                            option: PermissionOptionId::new(choice),
                        },
                    });
                }
                ThreadEvent::TurnEnd { reason, .. } => {
                    assert_eq!(*reason, StopReason::Completed);
                    live.push(entry);
                    break;
                }
                _ => {}
            }
            live.push(entry);
        }
        assert!(live.iter().any(|entry| matches!(&entry.event, ThreadEvent::ToolCallUpdate(update) if update.status == Some(status))));
        assert!(live.iter().any(|entry| matches!(&entry.event, ThreadEvent::MessageChunk { text } if text.starts_with(sentence))));

        let _ = engine.send(Command::ReplayThread {
            page: None,
            request: None,
            thread,
            after: None,
        });
        let EngineEvent::ThreadReplay { entries, .. } = next(&mut events).await else {
            panic!("expected replay");
        };
        assert_eq!(entries, live);
    }
}

#[tokio::test]
async fn failure_ends_the_turn_with_detail_from_the_driver() {
    let (_engine, mut events, _) = prompted("failed-turn").await;
    loop {
        if let EngineEvent::Thread { entry, .. } = next(&mut events).await
            && let ThreadEvent::TurnEnd { reason, detail, .. } = entry.event
        {
            assert_eq!(reason, StopReason::Failed);
            assert!(detail.is_some_and(|detail| detail.contains("reading the fixture")));
            break;
        }
    }
}

#[tokio::test]
async fn native_timeline_example_keeps_child_permission_and_outcomes_in_the_thread_log() {
    let (engine, mut events, thread) = prompted("native-subagents").await;
    let mut live = Vec::new();
    loop {
        let EngineEvent::Thread { entry, .. } = next(&mut events).await else {
            panic!("expected a thread event");
        };
        if let ThreadEvent::PermissionRequest { id, subagent, .. } = &entry.event {
            assert_eq!(subagent.as_deref(), Some("review-build"));
            let _ = engine.answer_fixture_permission(Command::AnswerPermission {
                reviewed_through: None,
                request: None,
                thread: thread.clone(),
                id: id.clone(),
                outcome: PermissionOutcome::Selected {
                    option: PermissionOptionId::new("allow"),
                },
            });
        }
        let ended = matches!(
            &entry.event,
            ThreadEvent::TurnEnd {
                reason: StopReason::Completed,
                ..
            }
        );
        live.push(entry);
        if ended {
            break;
        }
    }
    for (child, status) in [
        ("review-tests", SubagentStatus::Completed),
        ("review-build", SubagentStatus::Failed),
    ] {
        assert!(
            live.iter()
                .any(|entry| matches!(&entry.event, ThreadEvent::Subagent {
            id, status: actual, ..
        } if id == child && actual == &status))
        );
        assert!(live.iter().any(
            |entry| matches!(&entry.event, ThreadEvent::NativeSubagentEntry {
            id, item: NativeSubagentItem::MessageChunk { .. }, ..
        } if id == child)
        ));
    }
    let _ = engine.send(Command::ReplayThread {
        page: None,
        request: None,
        thread,
        after: None,
    });
    let EngineEvent::ThreadReplay { entries, .. } = next(&mut events).await else {
        panic!("expected replay");
    };
    assert_eq!(entries, live);
}
