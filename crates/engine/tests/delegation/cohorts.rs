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

#[tokio::test]
async fn six_serial_children_measure_automatic_parent_turns() {
    // A parent cannot launch while idle. In the first case each result turn
    // launches its successor and ends before that child's assignment settles.
    let idle = serial_request(Script::new(), 0);
    measure_serial_wakes(idle.clone().on_wake(idle), false, 6).await;

    let running = (0..6).fold(Script::new(), |script, index| {
        gated(serial_request(script, index), &format!("continue-{index}"))
    });
    measure_serial_wakes(running.on_wake(Script::new()), true, 1).await;
}

fn serial_request(script: Script, index: usize) -> Script {
    let key = format!("serial-{index}");
    report(
        launch(script, &key, request(&key, Harness::Antigravity)),
        &key,
    )
}

async fn measure_serial_wakes(script: Script, hold_parent: bool, expected: usize) {
    let mut app = App::start(EngineConfig::default().script("serial", script));
    let root = app.root("serial", PermissionMode::FullAccess).await;
    let mut after = avcode_events::Seq(0);
    for index in 0..6 {
        let (opening, link) = app
            .entry(&root, |entry| match &entry.event {
                ThreadEvent::DelegatedThreadLinked(link) if entry.seq > after => {
                    Some((entry.seq, link.clone()))
                }
                _ => None,
            })
            .await;
        after = opening;
        let child_gate = app.permission(&link.child, "log-repair").await;
        let parent_gate = if hold_parent {
            Some(app.permission(&root, &format!("continue-{index}")).await)
        } else {
            app.entry(&root, |entry| {
                (entry.seq > opening && matches!(entry.event, ThreadEvent::TurnEnd { .. }))
                    .then_some(())
            })
            .await;
            None
        };
        app.answer(&link.child, child_gate, "allow");
        app.result(&root, &link).await;
        if let Some(parent_gate) = parent_gate {
            assert!(!app.live(&root).iter().any(is_wake_opening));
            app.answer(&root, parent_gate, "allow");
        }
    }
    let last = app
        .entry(&root, |entry| match &entry.event {
            ThreadEvent::DelegationWakeChanged(wake)
                if wake.state == WakeState::Delivered && (entry.seq > after || hold_parent) =>
            {
                Some(wake.clone())
            }
            _ => None,
        })
        .await;
    delivery::after_wake_end(&mut app, &root, &last).await;
    assert_serial_wakes(&app.replay(&root).await, &last, expected);
}

fn assert_serial_wakes(log: &[ThreadLogEntry], last: &DelegationWake, expected: usize) {
    assert_eq!(
        log.iter().filter(|entry| is_wake_opening(entry)).count(),
        expected
    );
    let delivered: Vec<_> = log
        .iter()
        .filter_map(|entry| match &entry.event {
            ThreadEvent::DelegationWakeChanged(wake) if wake.state == WakeState::Delivered => {
                Some(wake)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        delivered
            .iter()
            .map(|wake| wake.delegations.len())
            .sum::<usize>(),
        6
    );
    assert!(delivered.iter().all(|wake| wake.cohort == last.cohort));
}

fn is_wake_opening(entry: &ThreadLogEntry) -> bool {
    matches!(
        entry.event,
        ThreadEvent::EngineMessage {
            source: avcode_events::EngineMessageSource::DelegationResults { .. },
            ..
        }
    )
}
