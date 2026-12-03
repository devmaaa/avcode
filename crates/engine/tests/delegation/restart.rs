use std::path::Path;

use avcode_events::{
    DelegationErrorCode, DelegationOutcome, EngineMessageSource, PermissionResolver, RejectionKind,
};
use avcode_storage::Store;

use super::*;

fn config(path: &Path, script: Script) -> EngineConfig {
    EngineConfig::default()
        .database_path(path)
        .script("parent", script)
}

#[tokio::test]
async fn restart_before_child_commit_keeps_both_pending_and_approved_launches_closed() {
    for approved in [false, true] {
        restart_before_launch(approved).await;
    }
}

async fn restart_before_launch(approved: bool) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.db");
    let mut app = App::start(config(&path, solo()));
    let root = app.root("parent", PermissionMode::Ask).await;
    let tool = app
        .entry(&root, |entry| match &entry.event {
            ThreadEvent::DelegationRequested(request) => Some(request.tool_call.clone()),
            _ => None,
        })
        .await;
    let approval = app.permission(&root, &tool.0).await;
    app.engine.shutdown();

    if approved {
        // Reproduce the durable boundary after the permission answer. The
        // engine has yet to consume the answer and commit the child.
        let mut store = Store::open(&path).unwrap();
        append(
            &mut store,
            &root,
            ThreadEvent::PermissionResolved {
                id: approval.clone(),
                outcome: PermissionOutcome::Selected {
                    option: PermissionOptionId::new("allow"),
                },
                by: PermissionResolver::Person,
            },
        );
    }
    let mut app = App::start(config(&path, solo()));
    let summaries = app.summaries().await;
    assert_eq!(summaries.len(), 1);
    assert!(summaries[0].pending_permissions.is_empty());
    app.answer(&root, approval, "allow");
    let log = app.replay(&root).await;
    assert!(log.iter().any(|entry| matches!(&entry.event,
        ThreadEvent::DelegationChanged { state: DelegationState::Rejected { error }, .. }
            if error.code == DelegationErrorCode::NoActiveTurn)));
    assert!(log.iter().any(|entry| matches!(
        entry.event,
        ThreadEvent::TurnEnd {
            reason: StopReason::Interrupted,
            ..
        }
    )));
    assert!(
        !log.iter()
            .any(|entry| matches!(entry.event, ThreadEvent::DelegatedThreadLinked(_)))
    );
}

#[tokio::test]
async fn restart_between_child_end_and_settlement_recovers_the_completed_result_for_manual_delivery()
 {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.db");
    let mut app = App::start(config(&path, solo()));
    let root = app.root("parent", PermissionMode::FullAccess).await;
    let link = app.link(&root).await;
    let approval = app.permission(&link.child, "log-repair").await;
    app.end(&root, StopReason::Completed).await;
    app.engine.shutdown();
    {
        let mut store = Store::open(&path).unwrap();
        append(
            &mut store,
            &link.child,
            ThreadEvent::PermissionResolved {
                id: approval,
                outcome: PermissionOutcome::Selected {
                    option: PermissionOptionId::new("allow"),
                },
                by: PermissionResolver::Person,
            },
        );
        append(&mut store, &link.child, message("Saved child answer"));
        append(
            &mut store,
            &link.child,
            ThreadEvent::TurnEnd {
                failure: None,
                stop_origin: None,
                reason: StopReason::Completed,
                detail: None,
            },
        );
    }
    let mut app = App::start(config(&path, solo()));
    let result = app.result(&root, &link).await;
    assert_eq!(result.outcome, DelegationOutcome::Completed);
    assert_eq!(result.excerpt, "Saved child answer");
    assert!(
        !app.replay(&root)
            .await
            .iter()
            .any(|entry| matches!(entry.event, ThreadEvent::EngineMessage { .. }))
    );
    manual(&mut app, &root).await;
    assert_eq!(
        app.wake(&root, WakeState::Delivered).await.delegations,
        [link.delegation]
    );
}

#[tokio::test]
async fn restart_after_launch_keeps_the_child_and_offers_an_interrupted_result_to_the_person() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.db");
    let mut app = App::start(config(&path, solo()));
    let root = app.root("parent", PermissionMode::AutoReview).await;
    let link = app.link(&root).await;
    app.permission(&link.child, "log-repair").await;
    app.end(&root, StopReason::Completed).await;
    app.engine.shutdown();

    let mut app = App::start(config(&path, solo()));
    let summaries = app.summaries().await;
    let child = summaries
        .iter()
        .find(|row| row.info.id == link.child)
        .unwrap();
    assert_eq!(child.info.parent.as_ref(), Some(&root));
    assert!(child.pending_permissions.is_empty());
    let result = app.result(&root, &link).await;
    assert_eq!(result.outcome, DelegationOutcome::Interrupted);
    let log = app.replay(&root).await;
    assert!(
        !log.iter()
            .any(|entry| matches!(entry.event, ThreadEvent::EngineMessage { .. }))
    );
    let child_log = app.replay(&link.child).await;
    assert!(matches!(
        child_log[0].event,
        ThreadEvent::PermissionModeChanged { .. }
    ));
    assert!(matches!(
        child_log[1].event,
        ThreadEvent::EngineMessage {
            source: EngineMessageSource::DelegatedAssignment { .. },
            ..
        }
    ));
    assert!(
        child_log
            .iter()
            .any(|entry| Some(entry.seq) == result.child_end
                && matches!(
                    entry.event,
                    ThreadEvent::TurnEnd {
                        reason: StopReason::Interrupted,
                        ..
                    }
                ))
    );
    manual(&mut app, &root).await;
    assert_eq!(
        app.wake(&root, WakeState::Delivered).await.delegations,
        [link.delegation]
    );
}

#[tokio::test]
async fn restart_after_wake_claim_requires_a_new_explicit_delivery() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.db");
    let mut app = App::start(config(&path, solo().hold_before_accepting_wake()));
    let root = app.root("parent", PermissionMode::FullAccess).await;
    let link = app.link(&root).await;
    let permission = app.permission(&link.child, "log-repair").await;
    app.answer(&link.child, permission, "allow");
    let claimed = app.wake(&root, WakeState::Claimed).await;
    app.engine.shutdown();

    let mut app = App::start(config(&path, solo()));
    let deferred = app.wake(&root, WakeState::Deferred).await;
    assert_eq!(deferred.id, claimed.id);
    assert_eq!(
        deferred.deferral,
        Some(avcode_events::WakeDeferral::Restart)
    );
    assert_eq!(
        app.summaries()
            .await
            .iter()
            .find(|row| row.info.id == root)
            .unwrap()
            .delegations
            .unwrap()
            .results_waiting,
        1
    );
    manual(&mut app, &root).await;
    let wake = app.wake(&root, WakeState::Delivered).await;
    assert_ne!(wake.id, claimed.id);
    assert_eq!(wake.delegations, claimed.delegations);
}

#[tokio::test]
async fn restart_after_wake_delivery_does_not_offer_its_results_again() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.db");
    let mut app = App::start(config(
        &path,
        solo().on_wake(Script::new().delegation(ScriptDelegation::Hold)),
    ));
    let root = app.root("parent", PermissionMode::FullAccess).await;
    let link = app.link(&root).await;
    let permission = app.permission(&link.child, "log-repair").await;
    app.answer(&link.child, permission, "allow");
    let delivered = app.wake(&root, WakeState::Delivered).await;
    app.engine.shutdown();

    let mut app = App::start(config(&path, solo()));
    let log = app.replay(&root).await;
    assert_eq!(
        log.iter()
            .filter(
                |entry| matches!(&entry.event, ThreadEvent::DelegationWakeChanged(wake)
        if wake.id == delivered.id && wake.state == WakeState::Delivered)
            )
            .count(),
        1
    );
    assert_eq!(
        log.iter()
            .filter(|entry| matches!(entry.event, ThreadEvent::EngineMessage { .. }))
            .count(),
        1
    );
    let request = app.request();
    let _ = app.engine.send(Command::DeliverDelegationResults {
        parent: root,
        request: Some(request),
    });
    app.find(|event| match event {
        EngineEvent::CommandRejected {
            request: Some(actual),
            kind: RejectionKind::Other,
            ..
        } if *actual == request => Some(()),
        _ => None,
    })
    .await;
}

#[tokio::test]
async fn failed_wake_acceptance_keeps_results_waiting_without_relaunching_the_child() {
    let mut app =
        App::start(EngineConfig::default().script("parent", solo().fail_to_accept_wake()));
    let root = app.root("parent", PermissionMode::AutoReview).await;
    let link = app.link(&root).await;
    let permission = app.permission(&link.child, "log-repair").await;
    app.answer(&link.child, permission, "allow");
    let deferred = app.wake(&root, WakeState::Failed).await;
    assert_eq!(
        deferred.failure,
        Some(avcode_events::WakeFailure::DriverFailed)
    );
    let log = app.replay(&root).await;
    assert!(log.iter().any(|entry| entry.seq > deferred.turn.unwrap().0
        && matches!(
            entry.event,
            ThreadEvent::TurnEnd {
                reason: StopReason::Failed,
                ..
            }
        )));
    let summaries = app.summaries().await;
    assert_eq!(summaries.len(), 2);
    assert_eq!(
        summaries
            .iter()
            .find(|row| row.info.id == root)
            .unwrap()
            .delegations
            .unwrap()
            .results_waiting,
        1
    );
}

async fn manual(app: &mut App, root: &ThreadId) {
    let request = app.request();
    let _ = app.engine.send(Command::DeliverDelegationResults {
        parent: root.clone(),
        request: Some(request),
    });
    app.find(|event| match event {
        EngineEvent::DelegationResultsDeliveryAccepted {
            request: Some(actual),
            ..
        } if *actual == request => Some(()),
        _ => None,
    })
    .await;
}

fn append(store: &mut Store, thread: &ThreadId, event: ThreadEvent) {
    let seq = store.last_seq(thread).unwrap().unwrap().next();
    store
        .append(
            thread,
            &ThreadLogEntry {
                seq,
                time_ms: 1,
                event,
            },
        )
        .unwrap();
}

#[tokio::test]
async fn restart_after_possible_write_requires_a_resend_with_a_duplicate_warning() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.db");
    let mut before = App::start(config(&path, solo().hold_after_dispatching_wake()));
    let root = before.root("parent", PermissionMode::FullAccess).await;
    let child = before.link(&root).await;
    let permission = before.permission(&child.child, "log-repair").await;
    before.answer(&child.child, permission, "allow");
    let dispatched = before.wake(&root, WakeState::Dispatched).await;
    before.engine.shutdown();

    // Version 1 discarded that an attempted write preceded a failed wake.
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute(
        "UPDATE delegation_ledgers
         SET ledger_json = json_set(ledger_json, '$.schema_version', 1, '$.wakes[0].state', 'failed')
         WHERE parent_id = ?1",
        [root.as_str()],
    ).unwrap();
    drop(db);

    let mut after = App::start(config(&path, solo()));
    let log = after.replay(&root).await;
    let uncertain = log
        .iter()
        .find_map(|entry| match &entry.event {
            ThreadEvent::DelegationWakeChanged(wake) if wake.state == WakeState::Unconfirmed => {
                Some(wake)
            }
            _ => None,
        })
        .expect("dispatch remains uncertain after restart");
    assert_eq!(uncertain.id, dispatched.id);
    let summary = after
        .summaries()
        .await
        .into_iter()
        .find(|summary| summary.info.id == root)
        .unwrap();
    assert!(summary.delegations.unwrap().resend_may_repeat);
    let log = after.replay(&root).await;
    assert_eq!(
        log.iter()
            .filter(|entry| matches!(entry.event, ThreadEvent::EngineMessage { .. }))
            .count(),
        1
    );
    manual(&mut after, &root).await;
    let delivered = after.wake(&root, WakeState::Delivered).await;
    assert_ne!(delivered.id, uncertain.id);
    assert_eq!(delivered.delegations, uncertain.delegations);
}
