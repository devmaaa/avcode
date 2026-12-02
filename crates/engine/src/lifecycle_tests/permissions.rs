use avcode_events::{PermissionId, PermissionOptionId, PermissionOutcome};

use super::*;
use scripted::permission_review::Boundary;

async fn pending(events: &mut EngineEvents) -> PermissionId {
    let event = observe(events, |event| {
        matches!(
            event,
            EngineEvent::Thread {
                entry: ThreadLogEntry {
                    event: ThreadEvent::PermissionRequest { .. },
                    ..
                },
                ..
            }
        )
    })
    .await;
    let EngineEvent::Thread {
        entry:
            ThreadLogEntry {
                event: ThreadEvent::PermissionRequest { id, .. },
                ..
            },
        ..
    } = event
    else {
        unreachable!();
    };
    id
}

fn answer(engine: &Engine, thread: &ThreadId, id: PermissionId, request: u64) {
    engine
        .answer_fixture_permission(Command::AnswerPermission {
            reviewed_through: None,
            thread: thread.clone(),
            id,
            request: Some(RequestId(request)),
            outcome: PermissionOutcome::Selected {
                option: PermissionOptionId::new("allow"),
            },
        })
        .unwrap();
}

#[tokio::test]
async fn a_late_tool_title_updates_the_pending_permission_summary() {
    let (engine, mut events) = start(make_engine_config()).unwrap();
    create(&engine, 1, None);
    let thread = started(&mut events, 1).await;
    prompt(&engine, &thread, "late tool title", 2);
    let id = pending(&mut events).await;
    observe_title(&mut events, &thread, &id, "Tool call").await;
    let EngineEvent::Thread { entry, .. } = observe(&mut events, |event| matches!(event,
        EngineEvent::Thread { thread: owner, entry: ThreadLogEntry { event: ThreadEvent::ToolCall(_), .. } }
            if owner == &thread
    )).await else { unreachable!() };
    observe_title(&mut events, &thread, &id, "Read notes").await;
    answer_review(&engine, &thread, &id, 3, Some(entry.seq), "allow");
    let _ = through_end(&mut events, &thread).await;
}

async fn observe_title(
    events: &mut EngineEvents,
    thread: &ThreadId,
    id: &PermissionId,
    title: &str,
) {
    observe(events, |event| matches!(event,
        EngineEvent::ThreadSummaryChanged { summary } if &summary.info.id == thread
            && summary.pending_permissions.iter().any(|pending| &pending.id == id && pending.title == title)
    )).await;
}

#[tokio::test]
async fn a_late_answer_cannot_match_the_next_turns_identical_options() {
    let (engine, mut events) = start(make_engine_config()).unwrap();
    create(&engine, 1, None);
    let thread = started(&mut events, 1).await;
    prompt(&engine, &thread, "ask", 2);
    let first = pending(&mut events).await;
    answer(&engine, &thread, first.clone(), 3);
    let _ = through_end(&mut events, &thread).await;

    prompt(&engine, &thread, "ask", 4);
    let second = pending(&mut events).await;
    assert_ne!(first, second);
    answer(&engine, &thread, first, 5);
    observe(&mut events, |event| {
        matches!(
            event,
            EngineEvent::CommandRejected {
                request: Some(RequestId(5)),
                kind: RejectionKind::PermissionNotWaiting,
                ..
            }
        )
    })
    .await;
    answer(&engine, &thread, second.clone(), 6);
    let entries = through_end(&mut events, &thread).await;
    assert!(
        matches!(&entries[..], [ThreadLogEntry { event: ThreadEvent::PermissionResolved { id, outcome: PermissionOutcome::Selected { .. }, .. }, .. }, ThreadLogEntry { event: ThreadEvent::TurnEnd { reason: StopReason::Completed, .. }, .. }] if id == &second)
    );
}

#[tokio::test]
async fn a_failed_turn_settles_a_pending_permission_after_an_unknown_entry() {
    let (engine, mut events) = start(make_engine_config()).unwrap();
    create(&engine, 1, None);
    let thread = started(&mut events, 1).await;
    prompt(&engine, &thread, "unknown failure", 2);
    let id = pending(&mut events).await;
    let entries = through_end(&mut events, &thread).await;
    assert!(matches!(&entries[..], [
        ThreadLogEntry { event: ThreadEvent::Unknown, .. },
        ThreadLogEntry { event: ThreadEvent::PermissionResolved { id: resolved, outcome: PermissionOutcome::Cancelled, .. }, .. },
        ThreadLogEntry { event: ThreadEvent::TurnEnd { reason: StopReason::Failed, .. }, .. },
    ] if resolved == &id));
}

#[tokio::test]
async fn permitting_requires_the_recorded_update_to_have_been_reviewed() {
    for owner in [None, Some("native")] {
        let config = EngineConfig::default().script("review-race", Boundary::script(owner));
        let (engine, mut events, thread) = start_review(config, PermissionMode::Ask).await;
        check_review(&engine, &mut events, &thread, owner.is_none()).await;
    }
}

#[tokio::test]
async fn a_delegated_child_checks_the_sequence_of_its_own_review() {
    use crate::{Script, ScriptDelegation, ScriptTool};
    use avcode_events::{Delegate, DelegationCall, Harness};

    let parent = Script::new()
        .delegation(ScriptDelegation::Submit {
            bind: "child".into(),
            tool: ScriptTool::Call(DelegationCall::Delegate(Delegate {
                client_request_id: "review-race".into(),
                task: "Review the code".into(),
                title: None,
                harness: Some(Harness::Antigravity),
                model: Some("review-race".into()),
                permission_mode: Some(PermissionMode::Ask),
            })),
        })
        .delegation(ScriptDelegation::Report {
            bind: "child".into(),
        })
        .on_wake(Script::new());
    let config = EngineConfig::default()
        .script("review-race", parent)
        .delegation_script(Harness::Antigravity, "review-race", Boundary::script(None));
    let (engine, mut events, parent) = start_review(config, PermissionMode::FullAccess).await;
    let launch = pending(&mut events).await;
    answer(&engine, &parent, launch, 10);
    let EngineEvent::Thread {
        entry:
            ThreadLogEntry {
                event: ThreadEvent::DelegatedThreadLinked(link),
                ..
            },
        ..
    } = observe(&mut events, |event| {
        matches!(
            event,
            EngineEvent::Thread {
                entry: ThreadLogEntry {
                    event: ThreadEvent::DelegatedThreadLinked(_),
                    ..
                },
                ..
            }
        )
    })
    .await
    else {
        unreachable!()
    };
    check_review(&engine, &mut events, &link.child, true).await;
}

async fn start_review(
    config: EngineConfig,
    permission_mode: PermissionMode,
) -> (Engine, EngineEvents, ThreadId) {
    let (engine, mut events) = start(config).unwrap();
    engine
        .send(Command::StartThread {
            choice: Default::default(),
            request: RequestId(1),
            driver: DriverSpec::Scripted {
                script: "review-race".into(),
            },
            parent: None,
            working_directory: None,
            permission_mode,
            initial_prompt: Some("Review".into()),
        })
        .unwrap();
    let thread = started(&mut events, 1).await;
    (engine, events, thread)
}

async fn check_review(
    engine: &Engine,
    events: &mut EngineEvents,
    thread: &ThreadId,
    allow_current: bool,
) {
    use avcode_events::{NativeSubagentItem, ToolCallUpdate};

    let id = pending(events).await;
    let EngineEvent::Thread { entry: update, .. } = observe(events, |event| {
        matches!(event, EngineEvent::Thread { thread: owner, entry: ThreadLogEntry {
            event: ThreadEvent::ToolCallUpdate(ToolCallUpdate { raw_input: Some(_), .. })
                | ThreadEvent::NativeSubagentEntry {
                    item: NativeSubagentItem::ToolCallUpdate(ToolCallUpdate { raw_input: Some(_), .. }), ..
                }, ..
        }, .. } if owner == thread)
    }).await else { unreachable!() };
    for (request, review) in [(2, None), (3, Some(Seq(update.seq.0 - 1)))] {
        answer_review(engine, thread, &id, request, review, "allow");
        let result = observe(events, |event| {
            matches!(event, EngineEvent::CommandRejected { request: Some(id), .. } if *id == RequestId(request))
                || matches!(event, EngineEvent::Thread {
                    thread: owner, entry: ThreadLogEntry { event: ThreadEvent::PermissionResolved { .. }, .. },
                } if owner == thread)
        }).await;
        assert!(
            matches!(
                &result,
                EngineEvent::CommandRejected {
                    kind: RejectionKind::PermissionReviewChanged,
                    ..
                }
            ),
            "unreviewed update must reject Allow: {result:?}"
        );
    }
    let (review, option) = if allow_current {
        (Some(update.seq), "allow")
    } else {
        (None, "reject")
    };
    answer_review(engine, thread, &id, 4, review, option);
    assert!(through_end(events, thread).await.iter().any(|entry| matches!(&entry.event,
        ThreadEvent::PermissionResolved { outcome: PermissionOutcome::Selected { option: selected }, .. } if selected.0 == option)));
}

fn answer_review(
    engine: &Engine,
    thread: &ThreadId,
    id: &PermissionId,
    request: u64,
    reviewed: Option<Seq>,
    option: &str,
) {
    let command = Command::AnswerPermission {
        thread: thread.clone(),
        id: id.clone(),
        request: Some(RequestId(request)),
        reviewed_through: reviewed,
        outcome: PermissionOutcome::Selected {
            option: PermissionOptionId::new(option),
        },
    };
    if reviewed.is_some() {
        engine.answer_fixture_permission(command).unwrap();
    } else {
        engine.send(command).unwrap();
    }
}

#[tokio::test]
async fn thread_grant_covers_waiting_matches_after_their_count_was_reviewed() {
    use avcode_events::PermissionResolver;

    let config = EngineConfig::default().script("review-race", Boundary::grant_script());
    let (engine, mut events, thread) = start_review(config, PermissionMode::Ask).await;
    let id = pending(&mut events).await;
    let EngineEvent::Thread { entry, .. } = observe(&mut events, |event| {
        matches!(
            event,
            EngineEvent::Thread {
                entry: ThreadLogEntry {
                    event: ThreadEvent::PermissionRequest { .. },
                    ..
                },
                ..
            }
        )
    })
    .await
    else {
        unreachable!()
    };
    answer_review(&engine, &thread, &id, 2, None, "always");
    let result = observe(&mut events, |event| {
        matches!(
            event,
            EngineEvent::CommandRejected {
                request: Some(RequestId(2)),
                ..
            } | EngineEvent::Thread {
                entry: ThreadLogEntry {
                    event: ThreadEvent::PermissionResolved { .. },
                    ..
                },
                ..
            }
        )
    })
    .await;
    assert!(matches!(
        result,
        EngineEvent::CommandRejected {
            kind: RejectionKind::PermissionReviewChanged,
            ..
        }
    ));
    answer_review(&engine, &thread, &id, 3, Some(entry.seq), "always");
    let entries = through_end(&mut events, &thread).await;
    let answers: Vec<_> = entries
        .iter()
        .filter_map(|entry| match &entry.event {
            ThreadEvent::PermissionResolved { by, .. } => Some(*by),
            _ => None,
        })
        .collect();
    assert_eq!(
        answers,
        [PermissionResolver::Person, PermissionResolver::Grant]
    );
}

#[tokio::test]
async fn a_saved_permission_answer_reports_a_closed_driver_reply() {
    check_closed_permission_reply(PermissionOutcome::Selected {
        option: PermissionOptionId::new("allow"),
    })
    .await;
}

#[tokio::test]
async fn a_saved_permission_refusal_reports_a_closed_driver_reply() {
    check_closed_permission_reply(PermissionOutcome::Cancelled).await;
}

async fn check_closed_permission_reply(outcome: PermissionOutcome) {
    let expected = outcome.clone();
    let (blocked, gate) = gate(|event| matches!(event, ThreadEvent::PermissionResolved { .. }));
    let (engine, mut events) = start(make_engine_config().log_store(Arc::new(gate))).unwrap();
    create(&engine, 1, None);
    let thread = started(&mut events, 1).await;
    prompt(&engine, &thread, "drop permission reply", 2);
    let id = pending(&mut events).await;
    engine
        .answer_fixture_permission(Command::AnswerPermission {
            reviewed_through: None,
            thread: thread.clone(),
            id: id.clone(),
            request: Some(RequestId(3)),
            outcome,
        })
        .unwrap();
    let release = blocked.entered().await;
    stop(&engine, &thread, 4);
    within(async {
        while !engine.stops.driver_has_returned(&thread) {
            tokio::task::yield_now().await;
        }
    })
    .await;
    drop(release);
    let _ = through_end(&mut events, &thread).await;
    let entries = replay(&engine, &mut events, &thread, None).await;
    assert!(entries.iter().any(|entry| matches!(
        &entry.event,
        ThreadEvent::PermissionResolved { id: saved, outcome, .. }
            if saved == &id && outcome == &expected
    )));
    let notice = format!(
        "Permission answer {} was saved but could not reach the harness.",
        id.0
    );
    assert!(entries.iter().any(|entry| matches!(
        &entry.event, ThreadEvent::EngineNotice { text }
            if text.starts_with(&notice) && text.contains("may still be waiting")
    )));
}
