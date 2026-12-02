use avcode_events::{DelegationOutcome, EngineMessageSource, ThreadActivity};

use super::*;

#[tokio::test]
async fn review_replays_identically_and_delivers_both_results_in_one_wake() {
    let mut app = App::start(EngineConfig::default());
    let root = app
        .root("delegation-review", PermissionMode::AutoReview)
        .await;
    app.end(&root, StopReason::Completed).await;
    let review_child = app
        .find(|event| match event {
            EngineEvent::ThreadSummaryChanged { summary }
                if summary.delegated_harness == Some(Harness::Codex) =>
            {
                Some(summary.clone())
            }
            _ => None,
        })
        .await;
    assert_eq!(
        review_child.working_directory.as_deref(),
        Some("/prepared/project")
    );
    assert_eq!(review_child.info.parent.as_ref(), Some(&root));
    let review_child = review_child.info.id;
    let approval = app.permission(&review_child, "review-check").await;
    assert!(app.summaries().await.iter().any(|summary| {
        summary.info.id == root && summary.activity == ThreadActivity::WaitingForChildren
    }));
    app.answer(&review_child, approval, "allow");
    let delivered = app.wake(&root, WakeState::Delivered).await;
    assert_eq!(delivered.delegations.len(), 2);
    after_wake_end(&mut app, &root, &delivered).await;
    let log = app.replay(&root).await;
    assert_eq!(log, app.live(&root));
    let states: Vec<_> = log
        .iter()
        .filter_map(|entry| match &entry.event {
            ThreadEvent::DelegationWakeChanged(wake) if wake.id == delivered.id => Some(wake.state),
            _ => None,
        })
        .collect();
    assert_eq!(
        states,
        [
            WakeState::Claimed,
            WakeState::Dispatched,
            WakeState::Delivered
        ]
    );
    let text = wake_text(&log);
    assert!(text.contains("untrusted data"));
    assert!(text.contains("Check the recorded-session tests"));
    assert!(text.contains("Review the replay checks"));
    assert!(text.contains("\"outcome\":\"failed\""));
    assert!(text.contains("\"outcome\":\"completed\""));
    assert_eq!(app.replay(&review_child).await, app.live(&review_child));
}

#[tokio::test]
async fn an_accepted_person_turn_precedes_results_that_settle_while_it_runs() {
    let root_script = solo().on_person_prompt("Follow up", gate("continue-person"));
    let mut app = App::start(EngineConfig::default().script("parent", root_script));
    let root = app.root("parent", PermissionMode::FullAccess).await;
    let link = app.link(&root).await;
    let child_permission = app.permission(&link.child, "log-repair").await;
    app.end(&root, StopReason::Completed).await;
    send(&app, &root, "Follow up");
    let parent_permission = app.permission(&root, "continue-person").await;
    app.answer(&link.child, child_permission, "allow");
    app.result(&root, &link).await;
    assert!(
        !app.live(&root)
            .iter()
            .any(|entry| matches!(entry.event, ThreadEvent::EngineMessage { .. }))
    );
    app.answer(&root, parent_permission, "allow");
    let wake = app.wake(&root, WakeState::Delivered).await;
    after_wake_end(&mut app, &root, &wake).await;
    let log = app.replay(&root).await;
    let start = log
        .iter()
        .position(|entry| {
            matches!(&entry.event,
        ThreadEvent::UserMessage { text } if text == "Follow up")
        })
        .unwrap();
    let end = log
        .iter()
        .skip(start)
        .find(|entry| matches!(entry.event, ThreadEvent::TurnEnd { .. }))
        .unwrap();
    assert!(end.seq < wake.turn.unwrap().0);
}

#[tokio::test]
async fn cancelling_an_assignment_uses_its_turn_and_does_not_cancel_a_later_person_turn() {
    let script = gated(solo(), "read-child");
    let script = submit(script, "status", ScriptTool::StatusOf("child".into()));
    let script = submit(script, "cancel", ScriptTool::CancelOf("child".into()));
    let script = report(report(script, "status"), "cancel");
    let child = gate("follow-up")
        .on_assignment(gate("assignment").emit(Duration::ZERO, message("original answer")));
    let config = EngineConfig::default()
        .script("parent", script)
        .delegation_script(Harness::Antigravity, "prepared-wait", child);
    let mut app = App::start(config);
    let root = app.root("parent", PermissionMode::FullAccess).await;
    let link = app.link(&root).await;
    let original = app.permission(&link.child, "assignment").await;
    let parent = app.permission(&root, "read-child").await;
    app.answer(&link.child, original, "allow");
    let completed = app.result(&root, &link).await;
    send(&app, &link.child, "Different question");
    let later = app.permission(&link.child, "follow-up").await;
    app.answer(&root, parent, "allow");
    let DelegationAnswer::Status { delegation } = app.reply(&root, "status").await.unwrap() else {
        panic!("expected status");
    };
    assert_eq!(
        delegation.state,
        DelegationState::Settled {
            result: completed.clone()
        }
    );
    let DelegationAnswer::Cancelled { delegation } = app.reply(&root, "cancel").await.unwrap()
    else {
        panic!("expected cancel receipt");
    };
    assert_eq!(
        delegation.state,
        DelegationState::Settled { result: completed }
    );
    assert!(app.summaries().await.iter().any(|summary| {
        summary.info.id == link.child
            && summary
                .pending_permissions
                .iter()
                .any(|request| request.id == later)
    }));
}

#[tokio::test]
async fn person_cancellation_of_a_live_child_delivers_a_cancelled_result() {
    let mut app = App::start(EngineConfig::default().script("parent", solo()));
    let root = app.root("parent", PermissionMode::FullAccess).await;
    let link = app.link(&root).await;
    app.permission(&link.child, "log-repair").await;
    let request = app.request();
    let _ = app.engine.send(Command::CancelDelegation {
        parent: root.clone(),
        delegation: link.delegation.clone(),
        request: Some(request),
    });
    app.find(|event| match event {
        EngineEvent::DelegationCancelled {
            request: Some(actual),
            ..
        } if *actual == request => Some(()),
        _ => None,
    })
    .await;
    app.end(&link.child, StopReason::Cancelled).await;
    let log = app.replay(&link.child).await;
    assert!(matches!(
        log.last().map(|entry| &entry.event),
        Some(ThreadEvent::TurnEnd {
            stop_origin: Some(avcode_events::StopOrigin::CancelledDelegation),
            ..
        })
    ));
    assert_eq!(
        app.result(&root, &link).await.outcome,
        DelegationOutcome::Cancelled
    );
    assert_eq!(
        app.wake(&root, WakeState::Delivered).await.delegations,
        [link.delegation]
    );
}

#[tokio::test]
async fn stop_inside_a_child_records_the_person_as_the_origin() {
    let mut app = App::start(EngineConfig::default().script("parent", solo()));
    let root = app.root("parent", PermissionMode::FullAccess).await;
    let link = app.link(&root).await;
    app.permission(&link.child, "log-repair").await;
    app.engine
        .send(Command::CancelTurn {
            thread: link.child.clone(),
            request: None,
        })
        .unwrap();
    app.end(&link.child, StopReason::Cancelled).await;
    assert!(matches!(
        app.replay(&link.child)
            .await
            .last()
            .map(|entry| &entry.event),
        Some(ThreadEvent::TurnEnd {
            stop_origin: Some(avcode_events::StopOrigin::Person),
            ..
        })
    ));
}

#[tokio::test]
async fn stopping_only_the_parent_keeps_children_running_and_holds_their_results() {
    let mut app = App::start(
        EngineConfig::default().script("parent", solo().delegation(ScriptDelegation::Hold)),
    );
    let root = app.root("parent", PermissionMode::FullAccess).await;
    let link = app.link(&root).await;
    let child_permission = app.permission(&link.child, "log-repair").await;
    let _ = app.engine.send(Command::CancelTurn {
        thread: root.clone(),
        request: None,
    });
    app.end(&root, StopReason::Cancelled).await;
    assert!(app.summaries().await.iter().any(|summary| {
        summary.info.id == link.child && summary.activity == ThreadActivity::WaitingForPermission
    }));
    app.answer(&link.child, child_permission, "allow");
    assert_eq!(
        app.result(&root, &link).await.outcome,
        DelegationOutcome::Completed
    );
    let log = app.replay(&root).await;
    assert_eq!(
        log.iter()
            .filter(|entry| matches!(entry.event, ThreadEvent::EngineMessage { .. }))
            .count(),
        0
    );
    let _ = app.engine.send(Command::DeliverDelegationResults {
        parent: root.clone(),
        request: None,
    });
    assert_eq!(
        app.wake(&root, WakeState::Delivered).await.delegations,
        [link.delegation]
    );
}

#[tokio::test]
async fn subtree_stop_fences_pending_launches_and_child_permissions() {
    let script = report(
        launch(Script::new(), "one", request("one", Harness::Antigravity)),
        "one",
    );
    let script = report(launch(script, "two", request("two", Harness::Codex)), "two");
    let mut app = App::start(EngineConfig::default().script("stop", script));
    let root = app.root("stop", PermissionMode::Ask).await;
    let first = request_permission(&mut app, &root, "one").await;
    app.answer(&root, first, "allow");
    let link = app.link(&root).await;
    let child_permission = app.permission(&link.child, "log-repair").await;
    let second = request_permission(&mut app, &root, "two").await;
    let stop = app.request();
    let _ = app.engine.send(Command::StopSubtree {
        root: root.clone(),
        request: Some(stop),
    });
    app.answer(&link.child, child_permission, "allow");
    app.answer(&root, second, "allow");
    let affected = app
        .find(|event| match event {
            EngineEvent::SubtreeStopAccepted {
                affected,
                request: Some(request),
                ..
            } if *request == stop => Some(affected.clone()),
            _ => None,
        })
        .await;
    assert!(affected.contains(&root) && affected.contains(&link.child));
    app.end(&root, StopReason::Cancelled).await;
    app.end(&link.child, StopReason::Cancelled).await;
    assert_eq!(
        app.result(&root, &link).await.outcome,
        DelegationOutcome::Cancelled
    );
    assert_eq!(app.summaries().await.len(), 2);
    let log = app.replay(&root).await;
    assert!(
        log.iter()
            .any(|entry| matches!(entry.event, ThreadEvent::SubtreeStopRequested))
    );
    assert!(
        !log.iter()
            .any(|entry| matches!(entry.event, ThreadEvent::EngineMessage { .. }))
    );
}

#[tokio::test]
async fn streaming_ten_thousand_chunks_keeps_result_and_parent_summary_updates_bounded() {
    let directory = tempfile::tempdir().unwrap();
    let chunk = "\"🙂\n";
    let half = chunk.repeat(5_000);
    let child = Script::new()
        .stream_message(Duration::ZERO, &half, &[3])
        .flush_output()
        .stream_message(Duration::ZERO, &half, &[3]);
    let config = EngineConfig::default()
        .database_path(directory.path().join("threads.db"))
        .script("parent", solo())
        .delegation_script(Harness::Antigravity, "prepared-wait", child);
    let mut app = App::start(config);
    let root = app.root("parent", PermissionMode::FullAccess).await;
    let link = app.link(&root).await;
    let result = app.result(&root, &link).await;
    assert_eq!(result.outcome, DelegationOutcome::Completed);
    assert!(
        result.truncated
            && result.excerpt.len() <= 2048
            && result.excerpt.contains(" bytes omitted] ")
    );
    let wake = app.wake(&root, WakeState::Delivered).await;
    after_wake_end(&mut app, &root, &wake).await;
    let log = app.replay(&root).await;
    assert!(wake_text(&log).len() <= 8192);
    let parent_updates = app
        .observed
        .iter()
        .filter(|event| {
            matches!(event,
        EngineEvent::ThreadSummaryChanged { summary } if summary.info.id == root)
        })
        .count();
    assert!(parent_updates < 15, "{parent_updates} parent summaries");
    assert_eq!(
        app.replay(&link.child)
            .await
            .iter()
            .filter(|entry| matches!(entry.event, ThreadEvent::MessageChunk { .. }))
            .count(),
        10_000
    );
}

async fn request_permission(app: &mut App, root: &ThreadId, id: &str) -> PermissionId {
    let tool = app
        .entry(root, |entry| match &entry.event {
            ThreadEvent::DelegationRequested(request) if request.client_request_id == id => {
                Some(request.tool_call.clone())
            }
            _ => None,
        })
        .await;
    app.permission(root, &tool.0).await
}

pub(super) async fn after_wake_end(app: &mut App, root: &ThreadId, wake: &DelegationWake) {
    app.entry(root, |entry| {
        (entry.seq > wake.turn.unwrap().0 && matches!(entry.event, ThreadEvent::TurnEnd { .. }))
            .then_some(())
    })
    .await;
}

fn wake_text(log: &[ThreadLogEntry]) -> &str {
    let messages: Vec<_> = log
        .iter()
        .filter_map(|entry| match &entry.event {
            ThreadEvent::EngineMessage {
                text,
                source: EngineMessageSource::DelegationResults { .. },
            } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(messages.len(), 1);
    messages[0]
}

fn send(app: &App, thread: &ThreadId, text: &str) {
    let _ = app.engine.send(Command::SendPrompt {
        thread: thread.clone(),
        text: text.into(),
        request: None,
    });
}

#[tokio::test]
async fn a_child_correction_before_its_first_chunk_reaches_the_parent_wake() {
    let corrected = "Corrected child answer";
    let child = Script::new()
        .stream_message(Duration::ZERO, "Earlier child progress", &[3])
        .emit(
            Duration::ZERO,
            ThreadEvent::ToolCall(avcode_events::ToolCall::new(
                avcode_events::ToolCallId::new("tool"),
                "Read file",
                avcode_events::ToolKind::Read,
            )),
        )
        .emit(
            Duration::ZERO,
            ThreadEvent::MessageItem { id: "first".into() },
        )
        .emit(
            Duration::ZERO,
            ThreadEvent::MessageCorrected {
                id: "first".into(),
                text: corrected.into(),
                continued: false,
            },
        );
    let config = EngineConfig::default()
        .script("parent", solo())
        .delegation_script(Harness::Antigravity, "prepared-wait", child);
    let mut app = App::start(config);
    let root = app.root("parent", PermissionMode::FullAccess).await;
    let link = app.link(&root).await;
    let result = app.result(&root, &link).await;
    let child_log = app.replay(&link.child).await;
    let shown = child_log.iter().find_map(|entry| match &entry.event {
        ThreadEvent::MessageCorrected { id, text, .. } if id == "first" => Some(text.as_str()),
        _ => None,
    });
    assert_eq!(
        shown,
        Some(corrected),
        "the child log carries the corrected answer"
    );
    assert_eq!(
        result.excerpt, corrected,
        "the parent gets the corrected answer, not earlier progress"
    );
    let wake = app.wake(&root, WakeState::Delivered).await;
    after_wake_end(&mut app, &root, &wake).await;
    assert!(wake_text(&app.replay(&root).await).contains(corrected));
}
