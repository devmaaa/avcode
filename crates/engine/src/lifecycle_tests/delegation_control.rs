use avcode_events::{DelegationLink, DelegationOutcome, DelegationState, Harness};
use tokio::sync::watch;

use crate::{Script, ScriptDelegation, ScriptTool};

use super::*;

#[tokio::test]
async fn assignment_cancel_keeps_a_child_end_that_wins_the_race() {
    for reason in [StopReason::Completed, StopReason::Failed] {
        race_stop(false, reason, true).await;
    }
}

#[tokio::test]
async fn subtree_stop_keeps_a_child_end_that_wins_the_race() {
    for reason in [StopReason::Completed, StopReason::Failed] {
        race_stop(true, reason, true).await;
    }
}

#[tokio::test]
async fn both_stop_commands_report_cancellation_when_the_stop_wins() {
    race_stop(false, StopReason::Completed, false).await;
    race_stop(true, StopReason::Completed, false).await;
}

async fn race_stop(subtree: bool, driver_reason: StopReason, child_wins: bool) {
    let (blocked, gate) = gate(|event| {
        matches!(
            event,
            ThreadEvent::DelegationChanged {
                state: DelegationState::Stopping,
                ..
            }
        )
    });
    let (finish, release) = watch::channel(false);
    let (engine, mut events, root) = start_parent(release, driver_reason, gate).await;
    let link = ready_child(&mut events).await;
    engine
        .send(if subtree {
            Command::StopSubtree {
                root,
                request: None,
            }
        } else {
            Command::CancelDelegation {
                parent: root,
                delegation: link.delegation,
                request: None,
            }
        })
        .unwrap();
    // The engine has checked the child's saved end but cannot send the stop
    // until the state change commits. Let the driver finish in that interval.
    let commit = blocked.entered().await;
    if child_wins {
        finish.send_replace(true);
        within(async {
            while !engine.stops.driver_has_returned(&link.child) {
                tokio::task::yield_now().await;
            }
        })
        .await;
    }
    drop(commit);
    let expected = if child_wins {
        driver_reason
    } else {
        StopReason::Cancelled
    };
    assert_outcome(&mut events, &link.child, expected).await;
}

async fn start_parent(
    release: watch::Receiver<bool>,
    driver_reason: StopReason,
    gate: gates::SharedGate,
) -> (Engine, EngineEvents, ThreadId) {
    let mut config = EngineConfig::default()
        .log_store(Arc::new(gate))
        .script("parent", parent_script());
    config.drivers.delegation_routes.register(
        Harness::Antigravity,
        "gated".into(),
        "lifecycle-test".into(),
    );
    config.drivers.test_driver = Some(Box::new(move || {
        Box::new(GatedChild {
            release: release.clone(),
            reason: driver_reason,
        })
    }));
    let (engine, mut events) = start(config).unwrap();
    engine
        .send(Command::StartThread {
            choice: Default::default(),
            request: RequestId(1),
            driver: DriverSpec::Scripted {
                script: "parent".into(),
            },
            parent: None,
            working_directory: None,
            permission_mode: PermissionMode::FullAccess,
            initial_prompt: Some("Review".into()),
        })
        .unwrap();
    let root = started(&mut events, 1).await;
    (engine, events, root)
}

pub(super) async fn ready_child(events: &mut EngineEvents) -> DelegationLink {
    let EngineEvent::Thread {
        entry:
            ThreadLogEntry {
                event: ThreadEvent::DelegatedThreadLinked(link),
                ..
            },
        ..
    } = observe(events, |event| {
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
    // Seeing the ready chunk means the child has entered its driver.
    observe(events, |event| {
        matches!(
            event, EngineEvent::Thread { thread, entry: ThreadLogEntry {
                event: ThreadEvent::MessageChunk { .. }, ..
            }} if *thread == link.child
        )
    })
    .await;
    link
}

async fn assert_outcome(events: &mut EngineEvents, child: &ThreadId, expected: StopReason) {
    let outcome = match expected {
        StopReason::Completed => DelegationOutcome::Completed,
        StopReason::Failed => DelegationOutcome::Failed,
        StopReason::Cancelled => DelegationOutcome::Cancelled,
        _ => unreachable!(),
    };
    let mut child_end = None;
    let mut settled = None;
    within(async {
        while child_end.is_none() || settled.is_none() {
            match events.recv().await.unwrap() {
                EngineEvent::Thread {
                    thread,
                    entry:
                        ThreadLogEntry {
                            event: ThreadEvent::TurnEnd { reason, .. },
                            ..
                        },
                } if thread == *child => child_end = Some(reason),
                EngineEvent::Thread {
                    entry:
                        ThreadLogEntry {
                            event:
                                ThreadEvent::DelegationChanged {
                                    state: DelegationState::Settled { result },
                                    ..
                                },
                            ..
                        },
                    ..
                } => settled = Some(result.outcome),
                _ => {}
            }
        }
    })
    .await;
    assert_eq!(child_end, Some(expected));
    assert_eq!(settled, Some(outcome));
}

pub(super) fn parent_script() -> Script {
    Script::new()
        .delegation(ScriptDelegation::Submit {
            bind: "child".into(),
            tool: ScriptTool::Call(avcode_events::DelegationCall::Delegate(
                avcode_events::Delegate {
                    client_request_id: "child".into(),
                    task: "Review the code".into(),
                    title: None,
                    harness: Some(Harness::Antigravity),
                    model: Some("gated".into()),
                    permission_mode: None,
                },
            )),
        })
        .delegation(ScriptDelegation::Report {
            bind: "child".into(),
        })
        .on_wake(Script::new())
}

struct GatedChild {
    release: watch::Receiver<bool>,
    reason: StopReason,
}

impl DriverSession for GatedChild {
    fn supported_permission_mode(&self, mode: PermissionMode) -> Option<PermissionMode> {
        Some(mode)
    }

    fn run_turn(
        &mut self,
        _: Prompt,
        turn: Turn,
    ) -> BoxFuture<'_, Result<StopReason, DriverError>> {
        Box::pin(async move {
            turn.emit(ThreadEvent::MessageChunk {
                text: "Ready".into(),
            });
            tokio::select! {
                _ = self.release.wait_for(|ready| *ready) => Ok(self.reason),
                () = turn.cancelled() => Ok(StopReason::Cancelled),
            }
        })
    }
}
