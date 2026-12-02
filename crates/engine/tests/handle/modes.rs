use super::*;

#[tokio::test]
async fn narrowing_answers_a_pending_request_and_widening_waits_for_the_next_turn() {
    let (engine, mut events) = start(EngineConfig::default().script_delay_factor(0.)).unwrap();
    let (thread, _) = start_thread(&engine, &mut events, "permission", 1).await;
    prompt(&engine, &thread);
    let id = request(&mut events, &thread).await;
    change(&engine, &thread, PermissionMode::ReadOnly);
    expect_mode(
        &mut events,
        &thread,
        PermissionMode::ReadOnly,
        PermissionMode::ReadOnly,
        PermissionModeCause::Person,
    )
    .await;
    let remaining = events_of(&until_turn_end(&mut events, &thread).await);
    assert_eq!(
        remaining[0],
        resolved(id, "reject", PermissionResolver::Mode)
    );
    assert!(
        remaining
            .iter()
            .any(|event| matches!(event, ThreadEvent::ToolCallUpdate(update)
        if update.status == Some(ToolStatus::Failed)))
    );

    change(&engine, &thread, PermissionMode::FullAccess);
    let EngineEvent::Thread { thread: of, entry } = next(&mut events).await else {
        panic!("expected the waiting mode");
    };
    assert_eq!(of, thread);
    assert_eq!(
        entry.event,
        ThreadEvent::PermissionModeWaiting {
            requested: PermissionMode::FullAccess
        }
    );
    let _ = engine.send(Command::ReplayThread {
        page: None,
        request: None,
        thread: thread.clone(),
        after: None,
    });
    let EngineEvent::ThreadReplay { entries, .. } = next(&mut events).await else {
        panic!("wider mode was published before the next turn");
    };
    assert_eq!(
        entries
            .iter()
            .filter(|entry| matches!(entry.event, ThreadEvent::PermissionModeChanged { .. }))
            .count(),
        2
    );
    prompt(&engine, &thread);
    expect_mode(
        &mut events,
        &thread,
        PermissionMode::FullAccess,
        PermissionMode::FullAccess,
        PermissionModeCause::Person,
    )
    .await;
    let id = request(&mut events, &thread).await;
    answer(&engine, &thread, id.clone(), "reject");
    assert_eq!(
        until_turn_end(&mut events, &thread).await[0].event,
        resolved(id, "reject", PermissionResolver::Person)
    );
}

#[tokio::test]
async fn a_child_is_clamped_at_start_and_when_its_parent_narrows() {
    let (engine, mut events) = start(EngineConfig::default().script_delay_factor(0.)).unwrap();
    let (parent, _) = start_thread(&engine, &mut events, "permission", 1).await;
    let _ = engine.send(Command::StartThread {
        choice: Default::default(),
        initial_prompt: None,
        request: RequestId(2),
        driver: scripted("permission"),
        parent: Some(parent.clone()),
        working_directory: Some("ignored-by-the-scripted-driver".into()),
        permission_mode: PermissionMode::FullAccess,
    });
    let EngineEvent::ThreadStarted { thread, .. } = next(&mut events).await else {
        panic!("expected the child to start");
    };
    let child = thread.id;
    assert_started_mode(
        &mut events,
        &child,
        PermissionMode::FullAccess,
        PermissionMode::Ask,
    )
    .await;
    prompt(&engine, &child);
    let id = request(&mut events, &child).await;
    change(&engine, &parent, PermissionMode::ReadOnly);
    let mut saw_parent = false;
    let mut child_events = Vec::new();
    while !saw_parent || !matches!(child_events.last(), Some(ThreadEvent::TurnEnd { .. })) {
        let EngineEvent::Thread { thread, entry } = next(&mut events).await else {
            panic!("expected a thread event");
        };
        if thread == parent {
            assert_eq!(
                entry.event,
                ThreadEvent::PermissionModeChanged {
                    requested: PermissionMode::ReadOnly,
                    effective: PermissionMode::ReadOnly,
                    cause: PermissionModeCause::Person,
                }
            );
            saw_parent = true;
        } else {
            assert_eq!(thread, child);
            child_events.push(entry.event);
        }
    }
    assert_eq!(
        child_events[0],
        ThreadEvent::PermissionModeChanged {
            requested: PermissionMode::Ask,
            effective: PermissionMode::ReadOnly,
            cause: PermissionModeCause::Parent,
        }
    );
    assert_eq!(
        child_events[1],
        resolved(id, "reject", PermissionResolver::Mode)
    );
    change(&engine, &child, PermissionMode::FullAccess);
    expect_mode(
        &mut events,
        &child,
        PermissionMode::FullAccess,
        PermissionMode::ReadOnly,
        PermissionModeCause::Person,
    )
    .await;
}

#[tokio::test]
async fn a_harness_cannot_widen_its_mode_and_narrower_reports_are_recorded() {
    let (engine, mut events) = start(EngineConfig::default().script_delay_factor(0.)).unwrap();
    let (thread, _) = start_thread(&engine, &mut events, "permission-mode-change", 1).await;
    prompt(&engine, &thread);
    assert!(matches!(
        next(&mut events).await,
        EngineEvent::Thread {
            entry: ThreadLogEntry {
                event: ThreadEvent::UserMessage { .. },
                ..
            },
            ..
        }
    ));
    expect_mode(
        &mut events,
        &thread,
        PermissionMode::FullAccess,
        PermissionMode::Ask,
        PermissionModeCause::Harness,
    )
    .await;
    expect_mode(
        &mut events,
        &thread,
        PermissionMode::ReadOnly,
        PermissionMode::ReadOnly,
        PermissionModeCause::Harness,
    )
    .await;
    until_turn_end(&mut events, &thread).await;
}

#[tokio::test]
async fn a_late_permission_answer_leaves_the_waiting_mode_until_the_person_replaces_it() {
    let (engine, mut events) = start(EngineConfig::default().script_delay_factor(0.)).unwrap();
    let (thread, _) = start_thread(&engine, &mut events, "permission", 1).await;
    prompt(&engine, &thread);
    let id = request(&mut events, &thread).await;
    change(&engine, &thread, PermissionMode::FullAccess);
    let EngineEvent::Thread { entry, .. } = next(&mut events).await else {
        panic!("expected the waiting mode");
    };
    let waiting = ThreadEvent::PermissionModeWaiting {
        requested: PermissionMode::FullAccess,
    };
    assert_eq!(entry.event, waiting);
    answer(&engine, &thread, id.clone(), "unoffered-option");
    assert!(matches!(
        next(&mut events).await,
        EngineEvent::CommandRejected {
            kind: RejectionKind::PermissionNotWaiting,
            ..
        }
    ));
    let _ = engine.send(Command::ReplayThread {
        page: None,
        request: None,
        thread: thread.clone(),
        after: None,
    });
    let EngineEvent::ThreadReplay { entries, .. } = next(&mut events).await else {
        panic!("expected a replay");
    };
    assert_eq!(entries.last().unwrap().event, waiting);
    change(&engine, &thread, PermissionMode::Ask);
    expect_mode(
        &mut events,
        &thread,
        PermissionMode::Ask,
        PermissionMode::Ask,
        PermissionModeCause::Person,
    )
    .await;
    answer(&engine, &thread, id, "reject");
    until_turn_end(&mut events, &thread).await;

    prompt(&engine, &thread);
    assert!(matches!(
        next(&mut events).await,
        EngineEvent::Thread {
            entry: ThreadLogEntry {
                event: ThreadEvent::UserMessage { .. },
                ..
            },
            ..
        }
    ));
}

fn prompt(engine: &avcode_engine::Engine, thread: &ThreadId) {
    let _ = engine.send(Command::SendPrompt {
        request: None,
        thread: thread.clone(),
        text: "Try the modes".into(),
    });
}

fn change(engine: &avcode_engine::Engine, thread: &ThreadId, mode: PermissionMode) {
    let _ = engine.send(Command::SetPermissionMode {
        request: None,
        thread: thread.clone(),
        mode,
    });
}

fn answer(
    engine: &avcode_engine::Engine,
    thread: &ThreadId,
    id: avcode_events::PermissionId,
    option: &str,
) {
    let _ = engine.answer_fixture_permission(Command::AnswerPermission {
        reviewed_through: None,
        request: None,
        thread: thread.clone(),
        id,
        outcome: PermissionOutcome::Selected {
            option: PermissionOptionId::new(option),
        },
    });
}

fn resolved(id: avcode_events::PermissionId, option: &str, by: PermissionResolver) -> ThreadEvent {
    ThreadEvent::PermissionResolved {
        id,
        by,
        outcome: PermissionOutcome::Selected {
            option: PermissionOptionId::new(option),
        },
    }
}

async fn request(events: &mut EngineEvents, thread: &ThreadId) -> avcode_events::PermissionId {
    loop {
        let EngineEvent::Thread { thread: of, entry } = next(events).await else {
            panic!("expected a thread event");
        };
        assert_eq!(&of, thread);
        if let ThreadEvent::PermissionRequest { id, .. } = entry.event {
            return id;
        }
        assert!(!matches!(entry.event, ThreadEvent::TurnEnd { .. }));
    }
}

async fn expect_mode(
    events: &mut EngineEvents,
    thread: &ThreadId,
    requested: PermissionMode,
    effective: PermissionMode,
    cause: PermissionModeCause,
) {
    let EngineEvent::Thread { thread: of, entry } = next(events).await else {
        panic!("expected a thread event");
    };
    assert_eq!(&of, thread);
    assert_eq!(
        entry.event,
        ThreadEvent::PermissionModeChanged {
            requested,
            effective,
            cause
        }
    );
}
