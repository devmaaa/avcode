//! Numbered entries for permission states that do not require a real harness.

use avcode_events::{
    EngineEvent, PermissionId, PermissionMode, PermissionModeCause, PermissionOption,
    PermissionOptionId, PermissionOptionKind, PermissionOutcome, PermissionResolver, Seq,
    StopReason, ThreadEvent, ThreadLogEntry, ToolCall, ToolCallId, ToolKind, ToolStatus,
};

use crate::snapshots::{Fixture, Result};

pub(super) fn mode(
    requested: PermissionMode,
    effective: PermissionMode,
    cause: PermissionModeCause,
) -> ThreadEvent {
    ThreadEvent::PermissionModeChanged {
        requested,
        effective,
        cause,
    }
}

pub(super) fn events() -> Vec<ThreadEvent> {
    use PermissionMode::{AcceptEdits, Ask, FullAccess, ReadOnly};
    use PermissionModeCause::{Harness, Person};

    let mut events = vec![
        ThreadEvent::UserMessage {
            text: "Review the project and run its checks.".into(),
        },
        ThreadEvent::MessageChunk {
            text: "I’ll update the notes and check the tests.".into(),
        },
        mode(AcceptEdits, AcceptEdits, Person),
    ];
    events.extend(permission(
        call(
            "edit",
            "Edit the project’s permission review and release notes",
            ToolKind::Edit,
        ),
        PermissionOptionKind::AllowOnce,
        PermissionResolver::Mode,
        None,
    ));
    events.push(mode(FullAccess, AcceptEdits, Harness));
    events.push(mode(ReadOnly, ReadOnly, Person));
    events.extend(permission(
        call("write", "Write the change summary", ToolKind::Edit),
        PermissionOptionKind::RejectOnce,
        PermissionResolver::Mode,
        None,
    ));
    events.push(mode(Ask, Ask, Person));
    events.extend(permission(
        call("tests", "Run npm test again", ToolKind::Execute),
        PermissionOptionKind::AllowOnce,
        PermissionResolver::Grant,
        Some("npm test"),
    ));
    events.push(ThreadEvent::TurnEnd {
        failure: None,
        stop_origin: None,
        reason: StopReason::Completed,
        detail: None,
    });
    events
}

fn call(id: &str, title: &str, kind: ToolKind) -> ToolCall {
    ToolCall::new(ToolCallId::new(id), title, kind)
}

fn permission(
    mut call: ToolCall,
    kind: PermissionOptionKind,
    by: PermissionResolver,
    grant: Option<&str>,
) -> [ThreadEvent; 3] {
    let id = PermissionId::new(call.id.0.clone());
    let tool_call = call.id.clone();
    let option = PermissionOptionId::new("choice");
    call.status = if kind == PermissionOptionKind::AllowOnce {
        ToolStatus::Completed
    } else {
        ToolStatus::Failed
    };
    [
        ThreadEvent::ToolCall(call),
        ThreadEvent::PermissionRequest {
            target: None,
            id: id.clone(),
            tool_call,
            options: vec![PermissionOption {
                id: option.clone(),
                label: "Choice".into(),
                kind,
            }],
            grant: grant.map(str::to_owned),
            subagent: None,
        },
        ThreadEvent::PermissionResolved {
            id,
            outcome: PermissionOutcome::Selected { option },
            by,
        },
    ]
}

pub(in crate::snapshots) fn apply(fixture: &mut Fixture, events: Vec<ThreadEvent>) -> Result<()> {
    apply_at(fixture, events, 0)
}

pub(in crate::snapshots) fn apply_at(
    fixture: &mut Fixture,
    events: Vec<ThreadEvent>,
    time_ms: u64,
) -> Result<()> {
    let prepared_permissions = events.iter().any(|event| {
        matches!(
            event,
            ThreadEvent::PermissionRequest { .. }
                | ThreadEvent::PermissionResolved { .. }
                | ThreadEvent::ToolCallUpdate(_)
                | ThreadEvent::TurnEnd { .. }
        )
    });
    fixture.update(|view, window, cx| {
        let tab = view
            .active_tab()
            .ok_or("no thread for the permission scene")?;
        let mut seq = tab.copy.borrow().last_seq().map_or(Seq::FIRST, Seq::next);
        let thread = tab.info.id.clone();
        let batch = events
            .into_iter()
            .map(|event| {
                let entry = ThreadLogEntry {
                    seq,
                    time_ms,
                    event,
                };
                seq = seq.next();
                EngineEvent::Thread {
                    thread: thread.clone(),
                    entry,
                }
            })
            .collect();
        view.apply_batch(batch, window, cx);
        if prepared_permissions {
            view.snapshot_apply_permission_timeline(&thread, window, cx);
        }
        Ok(())
    })?
}
