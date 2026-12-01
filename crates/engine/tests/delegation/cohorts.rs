use avcode_events::{RejectionKind, ThreadActivity};

use super::*;

#[tokio::test]
async fn rejecting_a_stop_for_an_idle_parent_preserves_its_automatic_wake() {
    let mut app = App::start(EngineConfig::default().script("parent", solo()));
    let root = app.root("parent", PermissionMode::FullAccess).await;
    let link = app.link(&root).await;
    let gate = app.permission(&link.child, "log-repair").await;
    app.end(&root, StopReason::Completed).await;
    assert!(app.summaries().await.iter().any(|summary| {
        summary.info.id == root && summary.activity == ThreadActivity::WaitingForChildren
    }));
    stop(&mut app, &root, false).await;
    app.answer(&link.child, gate, "allow");
    assert_eq!(
        app.wake(&root, WakeState::Delivered).await.delegations,
        [link.delegation]
    );
}

#[tokio::test]
async fn stopping_a_second_turn_leaves_the_first_cohort_automatic() {
    let second = gated(
        report(
            launch(
                Script::new(),
                "second",
                request("second", Harness::Antigravity),
            ),
            "second",
        ),
        "hold-parent",
    );
    let script = solo().on_person_prompt("Second", second);
    let mut app = App::start(EngineConfig::default().script("parent", script));
    let root = app.root("parent", PermissionMode::FullAccess).await;
    let first = app.link(&root).await;
    let first_gate = app.permission(&first.child, "log-repair").await;
    app.end(&root, StopReason::Completed).await;
    send(&app, &root, "Second");
    app.permission(&root, "hold-parent").await;
    let second = delegated(app.reply(&root, "second").await);
    let child = second.child.unwrap();
    let second_gate = app.permission(&child, "log-repair").await;
    stop(&mut app, &root, true).await;
    app.end(&root, StopReason::Cancelled).await;

    app.answer(&child, second_gate, "allow");
    app.answer(&first.child, first_gate, "allow");
    let wake = app.wake(&root, WakeState::Delivered).await;
    assert_eq!(wake.delegations, [first.delegation]);
    delivery::after_wake_end(&mut app, &root, &wake).await;
    deliver(&mut app, &root).await;
    assert_eq!(
        delivered_after(&mut app, &root, &wake).await.delegations,
        [second.id]
    );
}

#[tokio::test]
async fn a_child_launched_during_manual_delivery_wakes_the_parent_automatically() {
    let follow_up = report(
        launch(Script::new(), "again", request("again", Harness::Codex)),
        "again",
    );
    let script = solo().delegation(ScriptDelegation::Hold).on_wake(follow_up);
    let mut app = App::start(EngineConfig::default().script("parent", script));
    let root = app.root("parent", PermissionMode::FullAccess).await;
    let first = app.link(&root).await;
    let gate = app.permission(&first.child, "log-repair").await;
    stop(&mut app, &root, true).await;
    app.end(&root, StopReason::Cancelled).await;
    app.answer(&first.child, gate, "allow");
    app.result(&root, &first).await;
    deliver(&mut app, &root).await;
    let manual = app.wake(&root, WakeState::Delivered).await;
    assert_eq!(manual.delegations, [first.delegation]);
    let second = delegated(app.reply(&root, "again").await);
    let child = second.child.unwrap();
    let gate = app.permission(&child, "review-check").await;
    app.answer(&child, gate, "allow");
    let automatic = delivered_after(&mut app, &root, &manual).await;
    assert_eq!(automatic.delegations, [second.id]);
    assert_eq!(automatic.cohort, manual.cohort);
}

#[tokio::test]
async fn stopping_a_child_subtree_records_the_stop_without_creating_a_ledger() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let mut app = App::start(
        EngineConfig::default()
            .database_path(&path)
            .script("parent", solo()),
    );
    let root = app.root("parent", PermissionMode::FullAccess).await;
    let link = app.link(&root).await;
    app.permission(&link.child, "log-repair").await;
    let request = app.request();
    app.engine
        .send(Command::StopSubtree {
            root: link.child.clone(),
            request: Some(request),
        })
        .unwrap();
    let affected = app
        .find(|event| match event {
            EngineEvent::SubtreeStopAccepted {
                request: Some(actual),
                affected,
                ..
            } if *actual == request => Some(affected.clone()),
            _ => None,
        })
        .await;
    assert_eq!(affected, std::slice::from_ref(&link.child));
    app.end(&link.child, StopReason::Cancelled).await;
    let log = app.replay(&link.child).await;
    assert!(matches!(
        log.last().map(|entry| &entry.event),
        Some(ThreadEvent::TurnEnd {
            stop_origin: Some(avcode_events::StopOrigin::SubtreeStop),
            ..
        })
    ));
    assert!(
        log.iter()
            .any(|entry| matches!(entry.event, ThreadEvent::SubtreeStopRequested))
    );
    app.engine.shutdown();

    let connection = rusqlite::Connection::open(path).unwrap();
    let has_ledger: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM delegation_ledgers WHERE parent_id = ?1)",
            [link.child.as_str()],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!has_ledger);
}

async fn stop(app: &mut App, root: &ThreadId, accepts: bool) {
    let request = app.request();
    app.engine
        .send(Command::CancelTurn {
            thread: root.clone(),
            request: Some(request),
        })
        .unwrap();
    let accepted = app
        .find(|event| match event {
            EngineEvent::TurnStopAccepted {
                request: actual, ..
            } if *actual == request => Some(true),
            EngineEvent::CommandRejected {
                request: Some(actual),
                kind,
                ..
            } if *actual == request => {
                assert_eq!(*kind, RejectionKind::NoTurnRunning);
                Some(false)
            }
            _ => None,
        })
        .await;
    assert_eq!(accepted, accepts);
}

async fn deliver(app: &mut App, root: &ThreadId) {
    let request = app.request();
    app.engine
        .send(Command::DeliverDelegationResults {
            parent: root.clone(),
            request: Some(request),
        })
        .unwrap();
    app.find(|event| match event {
        EngineEvent::DelegationResultsDeliveryAccepted {
            request: Some(actual),
            ..
        } if *actual == request => Some(()),
        _ => None,
    })
    .await;
}

async fn delivered_after(
    app: &mut App,
    root: &ThreadId,
    previous: &DelegationWake,
) -> DelegationWake {
    app.entry(root, |entry| match &entry.event {
        ThreadEvent::DelegationWakeChanged(wake)
            if wake.state == WakeState::Delivered && wake.id != previous.id =>
        {
            Some(wake.clone())
        }
        _ => None,
    })
    .await
}

fn send(app: &App, thread: &ThreadId, text: &str) {
    app.engine
        .send(Command::SendPrompt {
            thread: thread.clone(),
            text: text.into(),
            request: None,
        })
        .unwrap();
}
