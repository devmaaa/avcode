//! Prepared log entries for states the engine does not yet publish in a script.

use avcode_events::{
    DelegationError, DelegationErrorCode, DelegationId, DelegationRequest, DelegationSelection,
    DelegationState, EngineEvent, Harness, PermissionId, PermissionMode, PermissionOption,
    PermissionOptionId, PermissionOptionKind, Seq, StopReason, ThreadEvent, ThreadLogEntry,
    ToolCall, ToolCallContent, ToolCallId, ToolKind, TurnId,
};

use crate::snapshots::{Fixture, Result};

pub(super) fn narrowed(fixture: &mut Fixture) -> Result<()> {
    let request = request(PermissionMode::AcceptEdits);
    let mut tool = ToolCall::new(
        request.tool_call.clone(),
        "Delegate storage review",
        ToolKind::Delegate,
    );
    tool.content.push(ToolCallContent::Text {
        text: "Codex · prepared-review\nFolder: /project\nPermission mode: Ask\n\nCompare the replay order with the saved storage records. Report the first boundary where the saved sequence could be discontinuous after an interrupted append.".into(),
    });
    let permission = ThreadEvent::PermissionRequest {
        target: None,
        id: PermissionId::new("prepared-launch"),
        tool_call: request.tool_call.clone(),
        options: [
            ("allow", "Allow once", PermissionOptionKind::AllowOnce),
            (
                "always",
                "Allow for the rest of this thread",
                PermissionOptionKind::AllowAlways,
            ),
            ("reject", "Reject", PermissionOptionKind::RejectOnce),
        ]
        .into_iter()
        .map(|(id, label, kind)| PermissionOption {
            id: PermissionOptionId::new(id),
            label: label.into(),
            kind,
        })
        .collect(),
        grant: Some("avcode:delegate".into()),
        subagent: None,
    };
    apply(
        fixture,
        vec![
            prompt(),
            ThreadEvent::ToolCall(tool),
            ThreadEvent::DelegationRequested(request),
            permission,
        ],
    )
}

pub(super) fn limit(fixture: &mut Fixture, scene: &str) -> Result<()> {
    let message = match scene {
        "delegation-limit-depth" => {
            "Only a parent thread can delegate. This thread is already a child."
        }
        "delegation-limit-children" => "This thread already has 3 unfinished delegated threads.",
        "delegation-limit-app" => "avcode already has 4 running delegated threads.",
        "delegation-limit-harness" => "Codex already has 2 running delegated threads.",
        "delegation-limit-turn" => {
            "This turn and its result turns already launched 6 delegated threads."
        }
        _ => return Err("unknown limit scene".into()),
    };
    let request = request(PermissionMode::Ask);
    let refused = ThreadEvent::DelegationChanged {
        delegation: request.id.clone(),
        state: DelegationState::Rejected {
            error: DelegationError {
                refusal: None,
                code: DelegationErrorCode::LimitReached,
                message: message.into(),
            },
        },
    };
    apply(
        fixture,
        vec![
            prompt(),
            super::setup::message("I’ll try to delegate the storage review."),
            ThreadEvent::DelegationRequested(request),
            refused,
            ThreadEvent::TurnEnd {
                failure: None,
                stop_origin: None,
                reason: StopReason::Completed,
                detail: None,
            },
        ],
    )
}

fn request(mode: PermissionMode) -> DelegationRequest {
    DelegationRequest {
        assignment: None,
        effective_mode: None,
        mode_narrowing: None,
        id: DelegationId("prepared-launch".into()),
        turn: TurnId(Seq::FIRST.next()),
        cohort: TurnId(Seq::FIRST.next()),
        client_request_id: "prepared-launch".into(),
        tool_call: ToolCallId::new("prepared-launch"),
        title: "Review storage recovery".into(),
        selection: DelegationSelection {
            harness: Harness::Codex,
            model: "prepared-review".into(),
        },
        requested_mode: mode,
        working_directory: None,
    }
}

fn prompt() -> ThreadEvent {
    ThreadEvent::UserMessage {
        text: "Check recovery after an interrupted append.".into(),
    }
}

fn apply(fixture: &mut Fixture, events: Vec<ThreadEvent>) -> Result<()> {
    let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    let time = u64::try_from(time.as_millis())?;
    fixture.update(|view, window, cx| {
        let tab = view.active_tab().ok_or("Missing prepared thread")?;
        let mut seq = tab.copy.borrow().last_seq().map_or(Seq::FIRST, Seq::next);
        let thread = tab.info.id.clone();
        let batch = events
            .into_iter()
            .map(|event| {
                let entry = ThreadLogEntry {
                    seq,
                    time_ms: time,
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
        Ok(())
    })?
}
