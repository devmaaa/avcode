use super::*;
use avcode_events::{
    DriverSpec, PermissionId, PermissionMode, PermissionModeCause, PermissionOutcome,
    PermissionResolver, ThreadId, ThreadInfo,
};

fn empty_thread() -> ThreadRecord {
    ThreadRecord {
        info: ThreadInfo {
            id: ThreadId::new("draft"),
            parent: None,
            driver: DriverSpec::Unknown,
        },
        harness_session_id: None,
        title: UNTITLED.into(),
        model: None,
        working_directory: None,
        permission_mode: PermissionMode::Ask,
        created_at_ms: 0,
        updated_at_ms: 0,
        projection: ThreadProjection::default(),
    }
}

#[test]
fn projects_turn_boundaries_and_permission_transitions() {
    use ThreadActivity::{Failed, Idle, Interrupted, Running, WaitingForPermission};

    let mut record = empty_thread();
    let request = |id| ThreadEvent::PermissionRequest {
        target: None,
        id: PermissionId::new(id),
        tool_call: ToolCallId::new(id),
        options: Vec::new(),
        grant: None,
        subagent: None,
    };
    let resolve = |id| ThreadEvent::PermissionResolved {
        id: PermissionId::new(id),
        outcome: PermissionOutcome::Cancelled,
        by: PermissionResolver::Person,
    };
    let end = |reason| ThreadEvent::TurnEnd {
        failure: None,
        stop_origin: None,
        reason,
        detail: None,
    };
    for (i, (event, activity, waiting, attention, instant)) in [
        (
            ThreadEvent::PermissionModeChanged {
                requested: PermissionMode::ReadOnly,
                effective: PermissionMode::ReadOnly,
                cause: PermissionModeCause::Person,
            },
            Idle,
            0,
            None,
            false,
        ),
        (
            ThreadEvent::UserMessage {
                text: "# Check this".into(),
            },
            Running,
            0,
            None,
            false,
        ),
        (request("auto"), Running, 0, None, true),
        (resolve("auto"), Running, 0, None, false),
        (request("a"), WaitingForPermission, 1, Some(5), false),
        (request("b"), WaitingForPermission, 2, Some(6), false),
        (resolve("b"), WaitingForPermission, 1, Some(6), false),
        (resolve("missing"), WaitingForPermission, 1, Some(6), false),
        (resolve("a"), Running, 0, Some(6), false),
        (end(StopReason::Failed), Failed, 0, Some(10), false),
        (
            ThreadEvent::UserMessage {
                text: "Second".into(),
            },
            Running,
            0,
            Some(10),
            false,
        ),
        (
            end(StopReason::Interrupted),
            Interrupted,
            0,
            Some(12),
            false,
        ),
        (end(StopReason::Cancelled), Idle, 0, Some(13), false),
    ]
    .into_iter()
    .enumerate()
    {
        let seq = i as u64 + 1;
        project(
            &mut record,
            &ThreadLogEntry {
                seq: Seq(seq),
                time_ms: seq,
                event,
            },
            Some("Work"),
            instant,
        );
        let result = record.summary();
        assert_eq!(result.activity, activity);
        assert_eq!(result.pending_permissions.len(), waiting);
        assert_eq!(result.last_attention_seq, attention.map(Seq));
        assert_eq!(
            result.turn_started_at_ms.is_some(),
            matches!(activity, Running | WaitingForPermission)
        );
        assert_eq!(result.permission_mode, PermissionMode::ReadOnly);
        if seq > 1 {
            assert_eq!(result.title, "Check this");
        }
    }
}

#[test]
fn projects_the_model_choice_and_the_reported_model_and_level() {
    use avcode_events::ModelChoice;

    let mut record = empty_thread();
    let choice = ModelChoice {
        model: Some("large".into()),
        reasoning_level: Some("high".into()),
    };
    for (seq, event, changed) in [
        (
            1,
            ThreadEvent::ModelChoiceChanged {
                choice: choice.clone(),
            },
            true,
        ),
        (
            2,
            ThreadEvent::ModelChoiceChanged {
                choice: choice.clone(),
            },
            false,
        ),
        (
            3,
            ThreadEvent::ThreadModelReported {
                model: "large-2".into(),
            },
            true,
        ),
        (
            4,
            ThreadEvent::ReasoningLevelReported {
                level: "high".into(),
            },
            true,
        ),
        (
            5,
            ThreadEvent::ReasoningLevelReported {
                level: "high".into(),
            },
            false,
        ),
    ] {
        assert!(affects_summary(&event));
        let entry = ThreadLogEntry {
            seq: Seq(seq),
            time_ms: seq,
            event,
        };
        assert_eq!(project(&mut record, &entry, None, false), changed, "{seq}");
    }
    let summary = record.summary();
    assert_eq!(summary.model_choice, choice);
    assert_eq!(summary.model.as_deref(), Some("large-2"));
    assert_eq!(summary.reasoning_level.as_deref(), Some("high"));

    let cleared = ThreadLogEntry {
        seq: Seq(6),
        time_ms: 6,
        event: ThreadEvent::ReasoningLevelCleared,
    };
    assert!(affects_summary(&cleared.event));
    assert!(project(&mut record, &cleared, None, false));
    assert_eq!(record.summary().reasoning_level, None);
    assert!(!project(&mut record, &cleared, None, false));
}

#[test]
fn stalled_activity_projects_only_inside_a_running_turn() {
    use ThreadActivity::{Idle, Running, Stalled};
    let mut record = empty_thread();
    for (index, (event, expected)) in [
        (ThreadEvent::TurnProgress { stalled: true }, Idle),
        (
            ThreadEvent::UserMessage {
                text: "Start".into(),
            },
            Running,
        ),
        (ThreadEvent::TurnProgress { stalled: true }, Stalled),
        (ThreadEvent::TurnProgress { stalled: false }, Running),
        (ThreadEvent::TurnProgress { stalled: true }, Stalled),
        (
            ThreadEvent::TurnEnd {
                reason: StopReason::Completed,
                detail: None,
                failure: None,
                stop_origin: None,
            },
            Idle,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let entry = ThreadLogEntry {
            seq: Seq(index as u64 + 1),
            time_ms: 2,
            event,
        };
        project(&mut record, &entry, None, false);
        assert_eq!(record.summary().activity, expected);
    }
}

#[test]
fn keeps_how_the_last_turn_ended_and_clears_it_when_a_turn_begins() {
    use avcode_events::{StopOrigin, StopReason, TurnEnding};
    let mut record = empty_thread();
    let at = |seq, event| ThreadLogEntry {
        seq: Seq(seq),
        time_ms: seq,
        event,
    };
    let end = |reason, detail: Option<&str>, stop_origin| ThreadEvent::TurnEnd {
        reason,
        failure: None,
        detail: detail.map(str::to_owned),
        stop_origin,
    };
    let user = || ThreadEvent::UserMessage {
        text: "Check".into(),
    };
    let apply = |record: &mut ThreadRecord, entry: &ThreadLogEntry| {
        project(record, entry, None, false);
    };
    apply(&mut record, &at(1, user()));
    assert_eq!(record.projection.last_turn_end, None);
    apply(
        &mut record,
        &at(
            2,
            end(StopReason::Cancelled, None, Some(StopOrigin::SubtreeStop)),
        ),
    );
    let kept = Some(TurnEnding {
        reason: StopReason::Cancelled,
        origin: Some(StopOrigin::SubtreeStop),
    });
    assert_eq!(record.projection.last_turn_end, kept);
    assert_eq!(record.summary().last_turn_end, kept);
    apply(&mut record, &at(3, user()));
    assert_eq!(record.projection.last_turn_end, None, "a new turn runs");
    // Older logs wrote the engine's repair as a cancellation.
    apply(
        &mut record,
        &at(
            4,
            end(
                StopReason::Cancelled,
                Some("The previous turn was interrupted before it could finish."),
                None,
            ),
        ),
    );
    assert_eq!(
        record.projection.last_turn_end.map(|end| end.reason),
        Some(StopReason::Interrupted)
    );
}

/// A stop requested for the running turn is kept until the turn ends,
/// however it ends, and a second request changes nothing.
#[test]
fn keeps_a_stop_request_only_while_its_turn_runs() {
    use avcode_events::StopReason;
    let at = |seq, event| ThreadLogEntry {
        seq: Seq(seq),
        time_ms: seq,
        event,
    };
    let user = || ThreadEvent::UserMessage {
        text: "Check".into(),
    };
    let mut record = empty_thread();
    assert!(
        !project(
            &mut record,
            &at(1, ThreadEvent::TurnStopRequested),
            None,
            false
        ),
        "no turn runs"
    );
    assert!(!record.summary().stop_requested);
    for (index, reason) in [
        StopReason::Cancelled,
        StopReason::Completed,
        StopReason::Failed,
        StopReason::Interrupted,
        StopReason::UsageLimit,
        StopReason::Unknown,
    ]
    .into_iter()
    .enumerate()
    {
        let seq = 10 * (index as u64 + 1);
        project(&mut record, &at(seq, user()), None, false);
        assert!(project(
            &mut record,
            &at(seq + 1, ThreadEvent::TurnStopRequested),
            None,
            false
        ));
        assert!(record.summary().stop_requested, "{reason:?}");
        assert!(
            !project(
                &mut record,
                &at(seq + 2, ThreadEvent::TurnStopRequested),
                None,
                false
            ),
            "a second request changes nothing"
        );
        project(
            &mut record,
            &at(
                seq + 3,
                ThreadEvent::TurnEnd {
                    reason,
                    failure: None,
                    detail: None,
                    stop_origin: None,
                },
            ),
            None,
            false,
        );
        assert!(!record.summary().stop_requested, "{reason:?}: ended");
    }
    // A new turn starts without it, even when a log lost the end.
    project(&mut record, &at(100, user()), None, false);
    project(
        &mut record,
        &at(101, ThreadEvent::TurnStopRequested),
        None,
        false,
    );
    project(&mut record, &at(102, user()), None, false);
    assert!(!record.summary().stop_requested);
}
