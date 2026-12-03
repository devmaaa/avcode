use super::*;
use avcode_engine::PermissionDetails;
use avcode_events::{NativeSubagentItem, RejectionKind, ToolCall, ToolKind};

#[tokio::test]
async fn a_reopened_thread_cannot_review_the_previous_sessions_input() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let tool = ToolCallId::new("reused");
    let ask = || {
        vec![PermissionOption {
            id: PermissionOptionId::new("allow"),
            label: "Allow".into(),
            kind: PermissionOptionKind::AllowOnce,
        }]
    };
    let script = |input: Option<&str>| {
        let mut call = ToolCall::new(tool.clone(), "Run", ToolKind::Execute);
        call.raw_input = input.map(str::to_owned);
        Script::new()
            .emit(Duration::ZERO, ThreadEvent::ToolCall(call))
            .ask_permission(Duration::ZERO, tool.clone(), ask())
    };
    let (engine, mut events) =
        start(config(&path).script("review", script(Some(r#"{"command":"printf earlier"}"#))))
            .unwrap();
    let (thread, _) = create(&engine, &mut events, 1, "review", None).await;
    prompt(&engine, &thread, "First turn");
    let (old_id, old_seq) = next_review_opening(&mut events, &thread).await;
    let receipt = RequestId(16);
    engine
        .send(Command::ReadPermissionReview {
            thread: thread.clone(),
            id: old_id,
            seq: old_seq,
            request: receipt,
        })
        .unwrap();
    let EngineEvent::PermissionReview {
        version: Some(version),
        ..
    } = next(&mut events).await
    else {
        panic!("the earlier turn must have received a version");
    };
    drop(engine);

    let (engine, mut events) = start(config(&path).script("review", script(None))).unwrap();
    prompt(&engine, &thread, "Second turn");
    let (id, seq) = next_review_opening(&mut events, &thread).await;
    engine
        .send(Command::ReadPermissionReview {
            thread: thread.clone(),
            id: id.clone(),
            seq,
            request: receipt,
        })
        .unwrap();
    let EngineEvent::PermissionReview {
        entries,
        scope_start,
        ..
    } = next(&mut events).await
    else {
        panic!("the new decision must be readable");
    };
    assert!(scope_start > old_seq);
    assert!(entries.iter().all(|entry| entry.seq > old_seq));
    assert!(entries.iter().any(
        |entry| matches!(&entry.event, ThreadEvent::ToolCall(call) if call.raw_input.is_none())
    ));
    engine
        .send(Command::AnswerPermission {
            thread,
            id,
            request: Some(receipt),
            reviewed_through: Some(version),
            outcome: PermissionOutcome::Selected {
                option: PermissionOptionId::new("allow"),
            },
        })
        .unwrap();
    assert!(
        matches!(next(&mut events).await, EngineEvent::CommandRejected {
        request: Some(key), kind: RejectionKind::PermissionReviewChanged, ..
    } if key == receipt)
    );
}

async fn next_review_opening(events: &mut EngineEvents, thread: &ThreadId) -> (PermissionId, Seq) {
    loop {
        let entry = live(events, thread).await;
        if let ThreadEvent::PermissionRequest { id, .. } = entry.event {
            return (id, entry.seq);
        }
    }
}

fn change(engine: &Engine, thread: &ThreadId, mode: PermissionMode) {
    let _ = engine.send(Command::SetPermissionMode {
        request: None,
        thread: thread.clone(),
        mode,
    });
}

#[tokio::test]
async fn a_wider_mode_waits_in_the_log_and_is_restored_on_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let (engine, mut events) =
        start(config(&path).script("permission", permission_script())).unwrap();
    let (thread, initial) = create(&engine, &mut events, 1, "permission", None).await;
    ask(&engine, &mut events, &thread, initial).await;
    change(&engine, &thread, PermissionMode::FullAccess);
    let waiting = ThreadEvent::PermissionModeWaiting {
        requested: PermissionMode::FullAccess,
    };
    let _ = engine.send(Command::ReplayThread {
        page: None,
        request: None,
        thread: thread.clone(),
        after: None,
    });
    assert_eq!(live(&mut events, &thread).await.event, waiting);
    let EngineEvent::ThreadReplay { entries, .. } = next(&mut events).await else {
        panic!("expected a replay");
    };
    assert_eq!(entries.last().unwrap().event, waiting);
    drop(engine);

    let (engine, mut events) = start(config(&path).script("permission", Script::new())).unwrap();
    let entries = replay(&engine, &mut events, &thread, None).await;
    assert!(entries.iter().any(|entry| entry.event == waiting));
    prompt(&engine, &thread, "Use the waiting mode.");
    let entries = turn(&mut events, &thread).await;
    assert_eq!(
        entries[0].event,
        ThreadEvent::PermissionModeChanged {
            requested: PermissionMode::FullAccess,
            effective: PermissionMode::FullAccess,
            cause: PermissionModeCause::Person,
        }
    );
    assert!(matches!(entries[1].event, ThreadEvent::UserMessage { .. }));
}

#[tokio::test]
async fn an_automatic_request_and_its_answer_are_saved_together() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let (engine, mut events) = start(config(&path).script("permission", grant_script())).unwrap();
    let (thread, _) = create(&engine, &mut events, 1, "permission", None).await;
    change(&engine, &thread, PermissionMode::ReadOnly);
    live(&mut events, &thread).await;
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TRIGGER refuse_permission_resolution BEFORE INSERT ON thread_log
         WHEN json_extract(NEW.event_json, '$.type') = 'permission_resolved'
         BEGIN SELECT RAISE(ABORT, 'cannot save the answer'); END;",
    )
    .unwrap();
    prompt(&engine, &thread, "Request a change in Read only.");
    assert!(matches!(
        live(&mut events, &thread).await.event,
        ThreadEvent::UserMessage { .. }
    ));
    assert!(matches!(next(&mut events).await,
        EngineEvent::ThreadSaveFailed { thread: of, .. } if of == thread
    ));
    let disk = avcode_storage::Store::open(&path).unwrap();
    assert!(
        disk.read_after(&thread, None)
            .unwrap()
            .iter()
            .all(|entry| !matches!(entry.event, ThreadEvent::PermissionRequest { .. }))
    );
}

#[tokio::test]
async fn a_narrowing_and_its_pending_answers_are_saved_together() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let (engine, mut events) = start(config(&path).script("permission", grant_script())).unwrap();
    let (thread, initial) = create(&engine, &mut events, 1, "permission", None).await;
    let (_, before) = ask(&engine, &mut events, &thread, initial).await;
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TRIGGER refuse_pending_resolution BEFORE INSERT ON thread_log
         WHEN json_extract(NEW.event_json, '$.type') = 'permission_resolved'
         BEGIN SELECT RAISE(ABORT, 'cannot save the answer'); END;",
    )
    .unwrap();
    change(&engine, &thread, PermissionMode::ReadOnly);
    assert!(
        matches!(next(&mut events).await, EngineEvent::ThreadSaveFailed { thread: of, .. } if of == thread)
    );
    let disk = avcode_storage::Store::open(&path).unwrap();
    assert_eq!(disk.read_after(&thread, None).unwrap(), before);
}

fn grant_script() -> Script {
    Script::new().ask_permission_with_details(
        Duration::ZERO,
        ToolCallId::new("command"),
        grant_options(),
        PermissionDetails {
            kind: ToolKind::Execute,
            grant: Some("printf done".into()),
            ..PermissionDetails::default()
        },
    )
}

fn grant_options() -> Vec<PermissionOption> {
    [
        ("allow", PermissionOptionKind::AllowOnce),
        ("always", PermissionOptionKind::AllowAlways),
        ("reject", PermissionOptionKind::RejectOnce),
    ]
    .into_iter()
    .map(|(id, kind)| PermissionOption {
        id: PermissionOptionId::new(id),
        label: id.into(),
        kind,
    })
    .collect()
}

fn answer(engine: &Engine, thread: &ThreadId, id: PermissionId, choice: &str) {
    let _ = engine.answer_fixture_permission(Command::AnswerPermission {
        reviewed_through: None,
        request: None,
        thread: thread.clone(),
        id,
        outcome: selected(choice),
    });
}

fn selected(choice: &str) -> PermissionOutcome {
    PermissionOutcome::Selected {
        option: PermissionOptionId::new(choice),
    }
}

#[tokio::test]
async fn a_grant_is_confined_to_the_thread_that_created_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let (engine, mut events) = start(config(&path).script("permission", grant_script())).unwrap();
    let (root, _) = create(&engine, &mut events, 1, "reply", None).await;
    let (parent, initial) = create(&engine, &mut events, 2, "permission", Some(root.clone())).await;
    let (id, _) = ask(&engine, &mut events, &parent, initial).await;
    answer(&engine, &parent, id, "always");
    turn(&mut events, &parent).await;

    for (request, ancestor) in [(3, parent.clone()), (4, root)] {
        let (thread, initial) =
            create(&engine, &mut events, request, "permission", Some(ancestor)).await;
        let (id, _) = ask(&engine, &mut events, &thread, initial).await;
        answer(&engine, &thread, id.clone(), "reject");
        assert_eq!(
            turn(&mut events, &thread).await[0].event,
            ThreadEvent::PermissionResolved {
                id,
                outcome: selected("reject"),
                by: PermissionResolver::Person,
            }
        );
    }
}

#[tokio::test]
async fn replay_creates_grants_only_from_a_person_selecting_an_offered_grant() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let (engine, mut events) = start(config(&path).script("permission", grant_script())).unwrap();
    let (thread, initial) = create(&engine, &mut events, 1, "permission", None).await;
    drop(engine);

    let grant = Some("printf done");
    let cases = [
        (grant, selected("allow"), PermissionResolver::Person, false),
        (grant, selected("always"), PermissionResolver::Mode, false),
        (grant, selected("always"), PermissionResolver::Grant, false),
        (
            grant,
            PermissionOutcome::Cancelled,
            PermissionResolver::Person,
            false,
        ),
        (None, selected("always"), PermissionResolver::Person, false),
        (grant, selected("always"), PermissionResolver::Person, true),
    ];
    let mut disk = avcode_storage::Store::open(&path).unwrap();
    let mut seq = initial.seq.next();
    for (index, (name, outcome, by, after_turn)) in cases.into_iter().enumerate() {
        let id = PermissionId::new(format!("recorded-{index}"));
        let opened = ThreadEvent::PermissionRequest {
            target: None,
            id: id.clone(),
            tool_call: ToolCallId::new("command"),
            options: grant_options(),
            grant: name.map(str::to_owned),
            subagent: None,
        };
        let resolved = ThreadEvent::PermissionResolved { id, outcome, by };
        let ended = ThreadEvent::TurnEnd {
            failure: None,
            stop_origin: None,
            reason: StopReason::Completed,
            detail: None,
        };
        let tail = if after_turn {
            [ended, resolved]
        } else {
            [resolved, ended]
        };
        let offset = std::iter::once(ThreadEvent::UserMessage {
            text: "Recorded request".into(),
        })
        .chain([opened])
        .chain(tail);
        for event in offset {
            disk.append(
                &thread,
                &ThreadLogEntry {
                    seq,
                    time_ms: initial.time_ms,
                    event,
                },
            )
            .unwrap();
            seq = seq.next();
        }
    }
    drop(disk);

    let (engine, mut events) = start(config(&path).script("permission", grant_script())).unwrap();
    let (id, _) = ask(&engine, &mut events, &thread, initial).await;
    answer(&engine, &thread, id.clone(), "reject");
    assert_eq!(
        turn(&mut events, &thread).await[0].event,
        ThreadEvent::PermissionResolved {
            id,
            outcome: selected("reject"),
            by: PermissionResolver::Person,
        }
    );
}

#[tokio::test]
async fn a_saved_intermediate_thread_does_not_hide_its_ancestors_limit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let (engine, mut events) = start(config(&path).script("permission", grant_script())).unwrap();
    let (root, _) = create(&engine, &mut events, 1, "reply", None).await;
    let (parent, _) = create(&engine, &mut events, 2, "reply", Some(root.clone())).await;
    let (leaf, initial) = create(&engine, &mut events, 3, "permission", Some(parent.clone())).await;
    drop(engine);

    let (engine, mut events) = start(config(&path).script("permission", grant_script())).unwrap();
    let (id, _) = ask(&engine, &mut events, &leaf, initial).await;
    change(&engine, &root, PermissionMode::ReadOnly);
    let mut root_narrowed = false;
    let mut leaf_events = Vec::new();
    while !root_narrowed || !matches!(leaf_events.last(), Some(ThreadEvent::TurnEnd { .. })) {
        let EngineEvent::Thread { thread, entry } = next(&mut events).await else {
            panic!("expected a thread event");
        };
        if thread == root {
            assert!(matches!(
                entry.event,
                ThreadEvent::PermissionModeChanged {
                    effective: PermissionMode::ReadOnly,
                    cause: PermissionModeCause::Person,
                    ..
                }
            ));
            root_narrowed = true;
        } else {
            assert_eq!(thread, leaf);
            leaf_events.push(entry.event);
        }
    }
    assert_eq!(
        leaf_events[0],
        ThreadEvent::PermissionModeChanged {
            requested: PermissionMode::Ask,
            effective: PermissionMode::ReadOnly,
            cause: PermissionModeCause::Parent,
        }
    );
    assert_eq!(
        leaf_events[1],
        ThreadEvent::PermissionResolved {
            id,
            outcome: selected("reject"),
            by: PermissionResolver::Mode,
        }
    );

    let (_, entry) = create(&engine, &mut events, 4, "reply", Some(parent)).await;
    assert!(matches!(
        entry.event,
        ThreadEvent::PermissionModeChanged {
            effective: PermissionMode::ReadOnly,
            ..
        }
    ));
}

#[tokio::test]
async fn a_failed_parent_narrowing_still_clamps_its_running_child() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let (engine, mut events) = start(config(&path).script("permission", grant_script())).unwrap();
    let (parent, parent_initial) = create(&engine, &mut events, 1, "reply", None).await;
    let (child, initial) =
        create(&engine, &mut events, 2, "permission", Some(parent.clone())).await;
    let (id, _) = ask(&engine, &mut events, &child, initial).await;
    let mut disk = avcode_storage::Store::open(&path).unwrap();
    disk.append(
        &parent,
        &ThreadLogEntry {
            seq: parent_initial.seq.next(),
            ..parent_initial
        },
    )
    .unwrap();
    change(&engine, &parent, PermissionMode::ReadOnly);
    let mut parent_failed = false;
    let mut child_narrowed = false;
    let mut child_refused = false;
    loop {
        match next(&mut events).await {
            EngineEvent::ThreadSaveFailed { thread, .. } if thread == parent => {
                parent_failed = true;
            }
            EngineEvent::Thread { thread, entry } if thread == child => match entry.event {
                ThreadEvent::PermissionModeChanged {
                    effective: PermissionMode::ReadOnly,
                    cause: PermissionModeCause::Parent,
                    ..
                } => child_narrowed = true,
                ThreadEvent::PermissionResolved {
                    id: resolved,
                    outcome: PermissionOutcome::Selected { option },
                    by: PermissionResolver::Mode,
                } => {
                    assert!(child_narrowed);
                    assert_eq!(resolved, id);
                    assert_eq!(option, PermissionOptionId::new("reject"));
                    child_refused = true;
                }
                ThreadEvent::TurnEnd { .. } => break,
                other => panic!("unexpected child event {other:?}"),
            },
            other => panic!("unexpected engine event {other:?}"),
        }
    }
    assert!(child_refused);
    if !parent_failed {
        assert!(
            matches!(next(&mut events).await, EngineEvent::ThreadSaveFailed { thread, .. } if thread == parent)
        );
    }
    let (new_child, initial) = create(&engine, &mut events, 3, "reply", Some(parent)).await;
    assert_ne!(new_child, child);
    assert!(matches!(
        initial.event,
        ThreadEvent::PermissionModeChanged {
            effective: PermissionMode::ReadOnly,
            ..
        }
    ));
}

#[tokio::test]
async fn a_narrower_saved_record_caps_an_older_log_on_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let (engine, mut events) = start(config(&path).script("permission", grant_script())).unwrap();
    let (thread, _) = create(&engine, &mut events, 1, "permission", None).await;
    drop(engine);
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute(
        r#"UPDATE threads SET permission_mode_json = '"read_only"'"#,
        [],
    )
    .unwrap();
    let (engine, mut events) = start(config(&path).script("permission", grant_script())).unwrap();
    prompt(&engine, &thread, "Keep the narrower saved mode.");
    let request = loop {
        let entry = live(&mut events, &thread).await;
        if let ThreadEvent::PermissionRequest { id, .. } = entry.event {
            break id;
        }
    };
    assert!(matches!(live(&mut events, &thread).await.event,
        ThreadEvent::PermissionResolved { id, by: PermissionResolver::Mode, .. } if id == request
    ));
}

#[tokio::test]
async fn reopening_after_a_failed_narrowing_drops_the_older_waiting_widening() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let (engine, mut events) = start(config(&path).script("permission", grant_script())).unwrap();
    let (thread, _) = create(&engine, &mut events, 1, "permission", None).await;
    change(&engine, &thread, PermissionMode::FullAccess);
    assert!(matches!(
        live(&mut events, &thread).await.event,
        ThreadEvent::PermissionModeWaiting { .. }
    ));
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TRIGGER refuse_the_mode BEFORE INSERT ON thread_log
         WHEN json_extract(NEW.event_json, '$.type') = 'permission_mode_changed'
         BEGIN SELECT RAISE(ABORT, 'cannot save the mode'); END;",
    )
    .unwrap();
    change(&engine, &thread, PermissionMode::ReadOnly);
    assert!(
        matches!(next(&mut events).await, EngineEvent::ThreadSaveFailed { thread: of, .. } if of == thread)
    );
    db.execute_batch("DROP TRIGGER refuse_the_mode").unwrap();
    prompt(&engine, &thread, "Use the narrower mode.");
    loop {
        match live(&mut events, &thread).await.event {
            ThreadEvent::PermissionModeChanged { effective, .. } => {
                assert_eq!(effective, PermissionMode::ReadOnly);
            }
            ThreadEvent::PermissionResolved { by, outcome, .. } => {
                assert_eq!(by, PermissionResolver::Mode);
                assert_eq!(outcome, selected("reject"));
                break;
            }
            ThreadEvent::UserMessage { .. } | ThreadEvent::PermissionRequest { .. } => {}
            other => panic!("unexpected event {other:?}"),
        }
    }
}

#[tokio::test]
async fn a_driver_input_omission_survives_a_preview_of_large_output() {
    for owner in [None, Some("child")] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("threads.sqlite");
        let script = omitted_permission(owner);
        let (engine, mut events) = start(config(&path).script("omitted", script)).unwrap();
        let (thread, _) = create(&engine, &mut events, 1, "omitted", None).await;
        prompt(&engine, &thread, "Edit this file.");
        let mut observed = Vec::new();
        let permission = loop {
            let entry = live(&mut events, &thread).await;
            let permission = match &entry.event {
                ThreadEvent::PermissionRequest {
                    id,
                    tool_call,
                    subagent,
                    ..
                } => {
                    assert_eq!(tool_call.0, "edit");
                    assert_eq!(subagent.as_deref(), owner);
                    Some(id.clone())
                }
                ThreadEvent::TurnEnd { .. } => panic!("the permission did not wait"),
                _ => None,
            };
            observed.push(entry);
            if let Some(id) = permission {
                break id;
            }
        };
        for entries in [
            &observed,
            &pages(&engine, &mut events, &thread, Some(Seq(1))).await,
        ] {
            let payload = entries
                .iter()
                .find_map(|entry| match &entry.event {
                    ThreadEvent::ToolCallUpdate(update)
                    | ThreadEvent::NativeSubagentEntry {
                        item: NativeSubagentItem::ToolCallUpdate(update),
                        ..
                    } => Some(update.payload),
                    _ => None,
                })
                .unwrap();
            assert_eq!(
                payload.raw_input_bytes,
                Some(90_000),
                "preview preserves the driver's omission"
            );
            assert_eq!(
                payload.raw_input_at, None,
                "unknown input has no saved original"
            );
            assert!(payload.raw_output_bytes.is_some());
        }
        engine
            .answer_fixture_permission(Command::AnswerPermission {
                reviewed_through: None,
                request: None,
                thread: thread.clone(),
                id: permission.clone(),
                outcome: PermissionOutcome::Selected {
                    option: PermissionOptionId::new("refuse"),
                },
            })
            .unwrap();
        assert!(
            turn(&mut events, &thread)
                .await
                .iter()
                .any(|entry| matches!(
                    &entry.event, ThreadEvent::PermissionResolved { id, .. } if id == &permission
                ))
        );
    }
}

fn omitted_permission(owner: Option<&str>) -> Script {
    use avcode_events::{PermissionTarget, ToolCall, ToolCallUpdate, ToolStatus};

    let id = ToolCallId::new("edit");
    let mut update = ToolCallUpdate::new(id.clone());
    update.raw_output = Some("x".repeat(80_000));
    // A driver may retain only a partial copy of an already omitted input.
    update.raw_input = owner.map(|_| "partial".repeat(12_000));
    // The driver knows part of the input was withheld but cannot supply it.
    update.payload.raw_input_bytes = Some(90_000);
    let entry = |event: ThreadEvent| match owner {
        Some(owner) => ThreadEvent::NativeSubagentEntry {
            id: owner.into(),
            item: NativeSubagentItem::from_event(event).unwrap(),
            owning_turn_start: None,
        },
        None => event,
    };
    let call = ToolCall::new(id.clone(), "Edit a file", ToolKind::Edit);
    let status = ToolCallUpdate::new(id.clone()).status(ToolStatus::Pending);
    Script::new()
        .emit(Duration::ZERO, entry(ThreadEvent::ToolCall(call)))
        .emit(Duration::ZERO, entry(ThreadEvent::ToolCallUpdate(update)))
        .emit(Duration::ZERO, entry(ThreadEvent::ToolCallUpdate(status)))
        .ask_permission_with_details(
            Duration::ZERO,
            id,
            vec![PermissionOption {
                id: PermissionOptionId::new("refuse"),
                label: "Refuse".into(),
                kind: PermissionOptionKind::RejectOnce,
            }],
            PermissionDetails {
                kind: ToolKind::Edit,
                subagent: owner.map(str::to_owned),
                target: Some(PermissionTarget::Path {
                    path: "/project/file".into(),
                }),
                ..PermissionDetails::default()
            },
        )
}
