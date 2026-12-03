//! A stop requested for a delegated thread's running turn is one fact in
//! its own log and summary, whoever asked, until the turn ends.

use avcode_events::{DelegationLink, Harness, ThreadSummary};
use tokio::sync::watch;

use super::delegation_control::{parent_script, ready_child};
use super::*;

#[derive(Clone, Copy, Debug)]
enum Asker {
    /// The parent cancels its delegation (as `avcode_cancel` does).
    Parent,
    /// The person stops the parent and everything under it.
    Subtree,
    /// The person stops the child's turn.
    Person,
}

#[tokio::test]
async fn every_stop_of_a_child_is_one_fact_in_its_summary_until_the_turn_ends() {
    for asker in [Asker::Parent, Asker::Subtree, Asker::Person] {
        let (release, held) = watch::channel(false);
        let (engine, mut events, root) = start_parent(held).await;
        let link = ready_child(&mut events).await;
        // Asked twice: the second request finds the turn already stopping.
        ask_to_stop(&engine, asker, &root, &link);
        ask_to_stop(&engine, asker, &root, &link);
        observe(&mut events, |event| {
            matches!(event, EngineEvent::ThreadSummaryChanged { summary }
                if summary.info.id == link.child && summary.stop_requested)
        })
        .await;
        release.send_replace(true);
        let end = through_end(&mut events, &link.child).await;
        assert!(
            matches!(
                end.last().map(|entry| &entry.event),
                Some(ThreadEvent::TurnEnd {
                    reason: StopReason::Cancelled,
                    ..
                })
            ),
            "{asker:?}"
        );
        let summary = listed(&engine, &mut events, &link.child).await;
        assert!(!summary.stop_requested, "{asker:?}: gone with the turn");
        let log = replay(&engine, &mut events, &link.child, None).await;
        let facts: Vec<_> = log
            .iter()
            .filter(|entry| entry.event == ThreadEvent::TurnStopRequested)
            .collect();
        assert_eq!(facts.len(), 1, "{asker:?}: one fact for two requests");
    }
}

fn ask_to_stop(engine: &Engine, asker: Asker, root: &ThreadId, link: &DelegationLink) {
    let command = match asker {
        Asker::Parent => Command::CancelDelegation {
            parent: root.clone(),
            delegation: link.delegation.clone(),
            request: None,
        },
        Asker::Subtree => Command::StopSubtree {
            root: root.clone(),
            request: None,
        },
        Asker::Person => Command::CancelTurn {
            thread: link.child.clone(),
            request: None,
        },
    };
    engine.send(command).unwrap();
}

async fn listed(engine: &Engine, events: &mut EngineEvents, thread: &ThreadId) -> ThreadSummary {
    engine
        .send(Command::ListThreads {
            request: RequestId(90),
            include_archived: true,
        })
        .unwrap();
    let EngineEvent::ThreadList { threads, .. } = observe(events, |event| {
        matches!(event, EngineEvent::ThreadList { request, .. } if *request == RequestId(90))
    })
    .await
    else {
        unreachable!()
    };
    threads
        .into_iter()
        .find(|summary| summary.info.id == *thread)
        .unwrap()
}

async fn start_parent(held: watch::Receiver<bool>) -> (Engine, EngineEvents, ThreadId) {
    let mut config = EngineConfig::default().script("parent", parent_script());
    config.drivers.delegation_routes.register(
        Harness::Antigravity,
        "gated".into(),
        "lifecycle-test".into(),
    );
    config.drivers.test_driver = Some(Box::new(move || {
        Box::new(HeldAfterStop { held: held.clone() })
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

/// A child whose harness takes a while to stop: it ends only once released
/// after the stop reached it, so the stop is seen in progress.
struct HeldAfterStop {
    held: watch::Receiver<bool>,
}

impl DriverSession for HeldAfterStop {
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
            turn.cancelled().await;
            let _ = self.held.wait_for(|released| *released).await;
            Ok(StopReason::Cancelled)
        })
    }
}
