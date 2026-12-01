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
