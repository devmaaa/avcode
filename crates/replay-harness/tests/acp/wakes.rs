use std::fs::{self, File};
use std::os::unix::fs::PermissionsExt;

use avcode_engine::{DiscoveryEnvironment, ProbeEnvironment};
use avcode_events::{
    Delegate, DelegationAnswer, DelegationId, DelegationOutcome, DelegationOverview,
    DelegationRequest, DelegationResult, DelegationSelection, DelegationState, DelegationStatus,
    DelegationWake, EngineMessageSource, Harness, RejectionKind, ThreadActivity, ThreadInfo,
    ThreadLogEntry, ThreadSummary, ToolCallId, TurnId, WakeId, WakeState,
};
use avcode_storage::{
    DelegationAssignment, DelegationCohort, DelegationLedger, DelegationReceipt, DelegationWrite,
    SavedDelegationLedger, Store, ThreadRecord,
};

use super::*;

#[tokio::test]
async fn an_acp_wake_is_delivered_after_the_prompt_reply() {
    assert_wake(WakeState::Delivered, StopReason::Completed).await;
}

#[tokio::test]
async fn an_unattributed_update_cannot_acknowledge_an_acp_wake() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut steps = wake_plan(path);
    steps.extend([
        prompt(4, "{{wake_text}}"),
        recording("delegation-wake-update"),
        json!({"expect":{"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":SESSION}}}),
        recording("cancelled-error"),
    ]);
    write_plan(path, &steps);
    let root = seed_completed_cohort(path);
    let (engine, mut events) = start(config(path)).unwrap();
    deliver(&engine, &root);
    let mut delivered = false;
    loop {
        if let EngineEvent::Thread { thread, entry } = next(&mut events).await
            && thread == root
        {
            delivered |= matches!(&entry.event, ThreadEvent::DelegationWakeChanged(wake) if wake.state == WakeState::Delivered);
            if matches!(entry.event, ThreadEvent::MessageChunk { .. }) {
                break;
            }
        }
    }
    assert!(!delivered);
    engine
        .send(Command::CancelTurn {
            thread: root.clone(),
            request: None,
        })
        .unwrap();
    loop {
        if let EngineEvent::Thread { thread, entry } = next(&mut events).await
            && thread == root
            && let ThreadEvent::TurnEnd { reason, .. } = entry.event
        {
            assert_eq!(reason, StopReason::Cancelled);
            break;
        }
    }
}

#[tokio::test]
async fn an_acp_wake_written_without_any_receipt_is_not_delivered() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut steps = wake_plan(path);
    steps.extend([prompt(4, "{{wake_text}}"), json!({"exit":0})]);
    write_plan(path, &steps);
    let root = seed_completed_cohort(path);
    let (engine, mut events) = start(config(path)).unwrap();
    deliver(&engine, &root);
    let (wake, _, _, _) = observe_wake(&mut events, &root).await;
    assert_ne!(wake.state, WakeState::Delivered);
}

fn wake_plan(path: &Path) -> Vec<Value> {
    [
        initialize(),
        recording("initialize"),
        create(path),
        recording("new-session"),
    ]
    .into_iter()
    .chain(legacy_mode(3, "default"))
    .collect()
}

fn deliver(engine: &Engine, root: &ThreadId) {
    engine
        .send(Command::DeliverDelegationResults {
            parent: root.clone(),
            request: Some(RequestId(1)),
        })
        .unwrap();
}

#[tokio::test]
async fn an_acp_wake_with_a_failed_prompt_write_keeps_results_for_manual_delivery() {
    assert_wake(WakeState::Failed, StopReason::Failed).await;
}

#[tokio::test]
async fn a_restart_recovers_a_running_child_while_discovery_remains_blocked() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().canonicalize().unwrap();
    let (config, _version_gate) = gated_discovery(&path);
    let root = seed_completed_cohort(&path);
    update_saved_cohort(&path, &root, |ledger| {
        ledger.requests[0].assignment.as_mut().unwrap().status.state = DelegationState::Running;
        ledger.cohorts[0].manual_delivery = false;
        (
            DelegationOverview {
                unfinished: 1,
                results_waiting: 0,
                resend_may_repeat: false,
            },
            Vec::new(),
        )
    });
    let child = ThreadId::new("child");
    Store::open(path.join("threads.sqlite"))
        .unwrap()
        .append(
            &child,
            &entry(
                1,
                ThreadEvent::EngineMessage {
                    text: "Assignment".into(),
                    source: EngineMessageSource::DelegatedAssignment {
                        parent: root.clone(),
                        delegation: DelegationId("review".into()),
                        selection: DelegationSelection {
                            harness: Harness::Codex,
                            model: "prepared-review".into(),
                        },
                    },
                },
            ),
        )
        .unwrap();
    let (mut engine, mut events) = start(config).unwrap();
    let (summary, entries) = recovered(&engine, &mut events, &root).await;
    assert_ne!(summary.activity, ThreadActivity::WaitingForChildren);
    assert_eq!(summary.delegations.unwrap().results_waiting, 1);
    assert!(matches!(&entries[..], [ThreadEvent::DelegationChanged {
        state: DelegationState::Settled { result }, ..
    }, ThreadEvent::DelegationWakeChanged(wake)]
        if result.outcome == DelegationOutcome::Interrupted && result.child_end == Some(Seq(2))
            && wake.deferral == Some(avcode_events::WakeDeferral::Restart)));
    engine.shutdown();
}

#[tokio::test]
async fn a_recovered_claim_is_deferred_and_can_be_delivered_once_after_discovery() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().canonicalize().unwrap();
    let (config, version_gate) = gated_discovery(&path);
    let root = seed_completed_cohort(&path);
    let original = save_unacknowledged_claim(&path, &root);
    let mut steps = vec![
        initialize(),
        recording("initialize"),
        create(&path),
        recording("new-session"),
    ];
    steps.extend(legacy_mode(3, "default"));
    steps.extend([prompt(4, "{{wake_text}}"), recording("delegation-wake")]);
    fs::write(
        path.join("replay.json"),
        json!({"args":["acp"],"steps":steps}).to_string(),
    )
    .unwrap();

    let (engine, mut events) = start(config).unwrap();
    let (summary, entries) = recovered(&engine, &mut events, &root).await;
    assert_eq!(summary.delegations.unwrap().results_waiting, 1);
    assert!(
        matches!(&entries[..], [ThreadEvent::DelegationWakeChanged(wake)]
        if wake.id == original && wake.state == WakeState::Deferred)
    );
    drop(version_gate);
    assert!(matches!(
        next(&mut events).await,
        EngineEvent::DiscoveryFinished { .. }
    ));
    engine
        .send(Command::DeliverDelegationResults {
            parent: root.clone(),
            request: Some(RequestId(2)),
        })
        .unwrap();
    let new_wake = wait_for_manual_delivery(&mut events).await;
    assert_ne!(new_wake.id, original);
    assert_eq!(new_wake.delegations, [DelegationId("review".into())]);
    engine
        .send(Command::DeliverDelegationResults {
            parent: root,
            request: Some(RequestId(3)),
        })
        .unwrap();
    assert!(matches!(
        next(&mut events).await,
        EngineEvent::CommandRejected {
            request: Some(RequestId(3)),
            kind: RejectionKind::Other,
            ..
        }
    ));
}

async fn wait_for_manual_delivery(events: &mut EngineEvents) -> DelegationWake {
    let mut delivered = None;
    let mut accepted = None;
    let mut ended = false;
    while delivered.is_none() || accepted.is_none() || !ended {
        match next(events).await {
            EngineEvent::Thread { entry, .. } => match entry.event {
                ThreadEvent::DelegationWakeChanged(wake) if wake.state == WakeState::Delivered => {
                    delivered = Some(wake);
                }
                ThreadEvent::TurnEnd { reason, .. } => {
                    assert_eq!(reason, StopReason::Completed);
                    ended = true;
                }
                _ => {}
            },
            EngineEvent::DelegationResultsDeliveryAccepted {
                wake,
                request: Some(RequestId(2)),
                ..
            } => {
                accepted = Some(wake);
            }
            EngineEvent::CommandRejected { reason, .. } => panic!("unexpected rejection: {reason}"),
            _ => {}
        }
    }
    let wake = delivered.unwrap();
    assert_eq!(accepted, Some(wake.id.clone()));
    wake
}

async fn recovered(
    engine: &Engine,
    events: &mut EngineEvents,
    root: &ThreadId,
) -> (ThreadSummary, Vec<ThreadEvent>) {
    engine
        .send(Command::ListThreads {
            request: RequestId(1),
            include_archived: true,
        })
        .unwrap();
    let mut entries = Vec::new();
    let mut published = Vec::new();
    loop {
        match tokio::time::timeout(PATIENCE, events.recv())
            .await
            .unwrap()
            .unwrap()
        {
            EngineEvent::Thread { thread, entry } if &thread == root => entries.push(entry.event),
            EngineEvent::ThreadSummaryChanged { summary } if &summary.info.id == root => {
                published.push(summary);
            }
            EngineEvent::ThreadList {
                request: RequestId(1),
                threads,
            } => {
                let summary = threads
                    .into_iter()
                    .find(|row| &row.info.id == root)
                    .unwrap();
                assert_eq!(published, std::slice::from_ref(&summary));
                return (summary, entries);
            }
            event => panic!("unexpected recovery event: {event:?}"),
        }
    }
}

fn gated_discovery(path: &Path) -> (EngineConfig, File) {
    let [home, bin, probes] = ["home", "bin", "probes"].map(|name| path.join(name));
    for folder in [&home, &bin, &probes] {
        fs::create_dir(folder).unwrap();
    }
    fs::write(home.join("signed-in"), []).unwrap();
    let executable = bin.join("replay-launcher");
    fs::write(&executable, format!(
        "#!/bin/sh\nif [ \"$1\" = --version ]; then exec \"$AVCODE_REPLAY_EXECUTABLE\" --version; fi\n{}",
        discovery::STAND_IN,
    )).unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    let gate_path = path.join("version-gate");
    let gate = File::create(&gate_path).unwrap();
    gate.lock().unwrap();
    fs::write(
        probes.join("replay.json"),
        json!({
            "args": ["--version"],
            "steps": [{"lock": gate_path}, {"stdout": "custom launcher\n"}, {"exit": 0}],
        })
        .to_string(),
    )
    .unwrap();
    let mut inputs = ProbeEnvironment::macos(home, vec![bin], probes);
    inputs.system_bins.clear();
    inputs.probe_timeout = PATIENCE;
    inputs.variables = vec![
        ("AVCODE_REPLAY_PROJECT".into(), path.as_os_str().to_owned()),
        (
            "AVCODE_REPLAY_EXECUTABLE".into(),
            env!("CARGO_BIN_EXE_avcode-replay-harness").into(),
        ),
    ];
    let discovery =
        DiscoveryEnvironment::new(inputs).with_executable(Harness::Antigravity, executable);
    (
        EngineConfig::default()
            .database_path(path.join("threads.sqlite"))
            .discovery(discovery),
        gate,
    )
}

fn save_unacknowledged_claim(path: &Path, root: &ThreadId) -> WakeId {
    let id = WakeId("unacknowledged".into());
    update_saved_cohort(path, root, |ledger| {
        ledger.cohorts[0].manual_delivery = false;
        ledger.cohorts[0].automatic_wakes = 1;
        let delegations = vec![DelegationId("review".into())];
        let wake = DelegationWake {
            deferral: None,
            failure: None,
            id: id.clone(),
            turn: Some(TurnId(Seq(3))),
            cohort: TurnId(Seq(1)),
            delegations: delegations.clone(),
            state: WakeState::Claimed,
        };
        ledger.wakes.push(wake.clone());
        (
            DelegationOverview {
                unfinished: 0,
                results_waiting: 1,
                resend_may_repeat: false,
            },
            vec![
                entry(
                    3,
                    ThreadEvent::EngineMessage {
                        text: "Results awaiting acknowledgement.".into(),
                        source: EngineMessageSource::DelegationResults {
                            wake: id.clone(),
                            delegations,
                        },
                    },
                ),
                entry(4, ThreadEvent::DelegationWakeChanged(wake)),
            ],
        )
    });
    id
}

fn update_saved_cohort(
    path: &Path,
    root: &ThreadId,
    update: impl FnOnce(&mut DelegationLedger) -> (DelegationOverview, Vec<ThreadLogEntry>),
) {
    let mut store = Store::open(path.join("threads.sqlite")).unwrap();
    let (_, SavedDelegationLedger::Available(mut ledger)) =
        store.delegation_ledgers().unwrap().pop().unwrap()
    else {
        panic!("ledger unavailable")
    };
    let (overview, entries) = update(&mut ledger);
    store
        .write_delegation(
            root,
            &entries,
            &DelegationWrite {
                ledger,
                overview,
                child: None,
            },
        )
        .unwrap();
}

async fn assert_wake(expected: WakeState, expected_stop: StopReason) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let hold_path = path.join("keep-replay-alive");
    let hold = File::create(&hold_path).unwrap();
    hold.lock().unwrap();
    let mut steps = vec![
        initialize(),
        recording("initialize"),
        create(path),
        recording("new-session"),
    ];
    let [set_mode, mode_reply] = legacy_mode(3, "default");
    steps.push(set_mode);
    if expected == WakeState::Failed {
        // Close the pipe before the reply that permits the prompt, and keep stdout open.
        steps.extend([json!("close_input"), mode_reply, json!({"lock":hold_path})]);
    } else {
        steps.extend([
            mode_reply,
            prompt(4, "{{wake_text}}"),
            recording("delegation-wake-reply-first"),
        ]);
    }
    write_plan(path, &steps);
    let root = seed_completed_cohort(path);
    let (mut engine, mut events) = start(config(path)).unwrap();
    let _ = engine.send(Command::DeliverDelegationResults {
        parent: root.clone(),
        request: Some(RequestId(1)),
    });
    let (final_wake, reason, detail, reply) = observe_wake(&mut events, &root).await;
    assert_eq!(final_wake.state, expected);
    assert_eq!(reason, expected_stop);
    if expected == WakeState::Failed {
        assert_eq!(
            final_wake.failure,
            Some(avcode_events::WakeFailure::DriverFailed)
        );
        assert!(detail.unwrap().contains("write"));
    } else {
        assert!(!reply);
    }
    engine.shutdown();
    let store = Store::open(path.join("threads.sqlite")).unwrap();
    let summary = store.thread(&root).unwrap().unwrap().summary();
    assert_eq!(
        summary.delegations.unwrap().results_waiting,
        usize::from(expected == WakeState::Failed)
    );
}

async fn observe_wake(
    events: &mut EngineEvents,
    root: &ThreadId,
) -> (DelegationWake, StopReason, Option<String>, bool) {
    let mut final_wake = None;
    let mut stop = None;
    let mut reply = false;
    while final_wake.is_none() || stop.is_none() {
        match next(events).await {
            EngineEvent::Thread { thread, entry } if &thread == root => match entry.event {
                ThreadEvent::DelegationWakeChanged(wake)
                    if wake.turn.is_some() && !wake.state.in_flight() =>
                {
                    final_wake = Some(wake);
                }
                ThreadEvent::TurnEnd { reason, detail, .. } => stop = Some((reason, detail)),
                ThreadEvent::MessageChunk { text } if text == "Result received." => reply = true,
                _ => {}
            },
            EngineEvent::CommandRejected { reason, .. } => panic!("wake rejected: {reason:?}"),
            _ => {}
        }
    }
    let (reason, detail) = stop.unwrap();
    (final_wake.unwrap(), reason, detail, reply)
}

fn seed_completed_cohort(directory: &Path) -> ThreadId {
    let mut store = Store::open(directory.join("threads.sqlite")).unwrap();
    let root = ThreadId::new("root");
    let child = ThreadId::new("child");
    let selection = DelegationSelection {
        harness: Harness::Codex,
        model: "prepared-review".into(),
    };
    let turn = TurnId(Seq(1));
    let status = DelegationStatus {
        id: DelegationId("review".into()),
        title: "Review".into(),
        selection: selection.clone(),
        effective_mode: PermissionMode::Ask,
        child: Some(child.clone()),
        pending_permissions: Vec::new(),
        state: DelegationState::Settled {
            result: DelegationResult {
                outcome: DelegationOutcome::Completed,
                excerpt: "Ready to share.".into(),
                truncated: false,
                child_end: Some(Seq(2)),
            },
        },
    };
    let request = DelegationRequest {
        id: status.id.clone(),
        turn,
        cohort: turn,
        client_request_id: "review".into(),
        tool_call: ToolCallId::new("review"),
        title: status.title.clone(),
        selection,
        requested_mode: PermissionMode::Ask,
        ..DelegationRequest::default()
    };
    store
        .create_thread_with_entries(
            &record(root.clone(), None, directory),
            &[
                entry(
                    1,
                    ThreadEvent::UserMessage {
                        text: "Review".into(),
                    },
                ),
                entry(
                    2,
                    ThreadEvent::TurnEnd {
                        failure: None,
                        stop_origin: None,
                        reason: StopReason::Completed,
                        detail: None,
                    },
                ),
            ],
        )
        .unwrap();
    store
        .write_delegation(
            &root,
            &[],
            &DelegationWrite {
                ledger: DelegationLedger {
                    requests: vec![DelegationReceipt {
                        turn,
                        args: Delegate {
                            client_request_id: "review".into(),
                            task: "Review".into(),
                            title: None,
                            harness: None,
                            model: None,
                            permission_mode: None,
                        },
                        reply: Some(Ok(DelegationAnswer::Delegated {
                            delegation: status.clone(),
                        })),
                        assignment: Some(DelegationAssignment {
                            request,
                            status,
                            child_turn: Some(turn),
                            permission_at_request: PermissionMode::Ask,
                            reported: false,
                        }),
                    }],
                    cohorts: vec![DelegationCohort {
                        turn,
                        manual_delivery: true,
                        ..DelegationCohort::default()
                    }],
                    ..DelegationLedger::default()
                },
                overview: DelegationOverview {
                    results_waiting: 1,
                    ..DelegationOverview::default()
                },
                child: Some((record(child, Some(root.clone()), directory), Vec::new())),
            },
        )
        .unwrap();
    root
}

fn entry(seq: u64, event: ThreadEvent) -> ThreadLogEntry {
    ThreadLogEntry {
        seq: Seq(seq),
        time_ms: seq,
        event,
    }
}

fn record(id: ThreadId, parent: Option<ThreadId>, directory: &Path) -> ThreadRecord {
    let driver = if parent.is_some() {
        DriverSpec::Scripted {
            script: "delegation-review-child".into(),
        }
    } else {
        DriverSpec::Antigravity
    };
    ThreadRecord {
        info: ThreadInfo { id, parent, driver },
        harness_session_id: None,
        title: "Review".into(),
        model: None,
        working_directory: Some(directory.to_str().unwrap().into()),
        permission_mode: PermissionMode::Ask,
        created_at_ms: 1,
        updated_at_ms: 1,
        projection: Default::default(),
    }
}
