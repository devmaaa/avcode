//! Permission mode exchanges with a replay harness.

use super::lifecycle::permission_denied;
use super::*;

#[tokio::test]
async fn every_mode_is_explicit_on_launch() {
    for (mode, argument) in [
        (PermissionMode::ReadOnly, "dontAsk"),
        (PermissionMode::Ask, "default"),
        (PermissionMode::AcceptEdits, "acceptEdits"),
        (PermissionMode::AutoReview, "auto"),
        (PermissionMode::FullAccess, "bypassPermissions"),
    ] {
        let mut replay = Replay::start_with_mode(
            &[
                message(PROMPT),
                started("prompt"),
                init(argument),
                success(),
            ],
            mode,
            argument,
        )
        .await;
        replay.prompt(PROMPT);
        assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    }
}

#[tokio::test]
async fn fixed_mode_mismatch_fails_the_turn() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        init("bypassPermissions"),
        emit("follow-up.ndjson"),
    ])
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(
        end(&events, StopReason::Failed)
            .unwrap()
            .contains("unexpected permission mode")
    );
    assert!(text(&events).is_empty());
}

#[tokio::test]
async fn wider_auto_review_startup_report_stops_before_the_prompt() {
    let mut replay = Replay::start_with_mode(&[], PermissionMode::AutoReview, "auto").await;
    let mut startup = plan_with_mode(
        &[
            message(PROMPT),
            started("prompt"),
            write("prompt-received", "yes"),
            success(),
        ],
        None,
        "auto",
    );
    startup["steps"][1] = emit("mode-wider-initialize.ndjson");
    std::fs::write(
        replay.directory.path().join("replay.json"),
        startup.to_string(),
    )
    .unwrap();
    replay.prompt(PROMPT);
    assert!(
        end(&replay.until_end().await, StopReason::Failed)
            .unwrap()
            .contains("unexpected permission mode")
    );
    assert!(!replay.directory.path().join("prompt-received").exists());
}

#[tokio::test]
async fn startup_without_a_mode_report_confirms_the_mode_before_the_prompt() {
    let mut replay = Replay::start(&[]).await;
    let mut startup = plan_with_handshake(
        &[
            set_mode("default"),
            mode_ack("default"),
            message(PROMPT),
            started("prompt"),
            success(),
        ],
        None,
    );
    startup["steps"][1] = frame(&json!({
        "type": "control_response", "response": { "subtype": "success",
            "request_id": "avcode-initialize", "response": {} },
    }));
    std::fs::write(
        replay.directory.path().join("replay.json"),
        startup.to_string(),
    )
    .unwrap();
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn wider_auto_review_init_fails_instead_of_changing_the_live_mode() {
    let mut replay = Replay::start_with_mode(
        &[
            message(PROMPT),
            started("prompt"),
            init("bypassPermissions"),
            set_mode("acceptEdits"),
            mode_ack("acceptEdits"),
            success(),
        ],
        PermissionMode::AutoReview,
        "auto",
    )
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(
        end(&events, StopReason::Failed)
            .unwrap()
            .contains("unexpected permission mode")
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, ThreadEvent::PermissionModeChanged { .. }))
    );
}

#[tokio::test]
async fn a_narrower_init_report_sets_the_effective_mode() {
    let mut replay = Replay::start_with_mode(
        &[
            message(PROMPT),
            started("prompt"),
            emit("mode-fallback.ndjson"),
            success(),
        ],
        PermissionMode::AutoReview,
        "auto",
    )
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(events.contains(&harness_mode(
        PermissionMode::AutoReview,
        PermissionMode::Ask
    )));
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn a_narrower_mode_acknowledgement_takes_effect_before_the_prompt() {
    let mut replay = Replay::start(&[]).await;
    let mut startup = plan_with_handshake(
        &[
            set_mode("default"),
            mode_ack("dontAsk"),
            message(PROMPT),
            started("prompt"),
            success(),
        ],
        None,
    );
    startup["steps"][1] = frame(&json!({
        "type": "control_response", "response": { "subtype": "success",
            "request_id": "avcode-initialize", "response": {} },
    }));
    std::fs::write(
        replay.directory.path().join("replay.json"),
        startup.to_string(),
    )
    .unwrap();
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(events.contains(&harness_mode(PermissionMode::Ask, PermissionMode::ReadOnly)));
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn narrowing_sets_the_live_mode_before_a_pending_tool_answer() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        init("default"),
        tool("pending"),
        set_mode("dontAsk"),
        mode_ack("dontAsk"),
        permission_denied("pending"),
        success(),
    ])
    .await;
    replay.prompt(PROMPT);
    let (_, id, _) = expect_permission(&mut replay).await;
    let _ = replay.engine.send(Command::SetPermissionMode {
        request: None,
        thread: replay.thread.clone(),
        mode: PermissionMode::ReadOnly,
    });
    let events = replay.until_end().await;
    assert!(events.contains(&ThreadEvent::PermissionResolved {
        id,
        by: PermissionResolver::Mode,
        outcome: PermissionOutcome::Selected {
            option: avcode_events::PermissionOptionId::new("reject_once")
        },
    }));
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn narrowing_sets_the_mode_between_turns_on_the_same_process() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        init("default"),
        success(),
        set_mode("dontAsk"),
        mode_ack("dontAsk"),
        offer("Continue.", "second"),
        started("second"),
        success(),
    ])
    .await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    let _ = replay.engine.send(Command::SetPermissionMode {
        request: None,
        thread: replay.thread.clone(),
        mode: PermissionMode::ReadOnly,
    });
    assert_eq!(
        replay.event().await,
        ThreadEvent::PermissionModeChanged {
            requested: PermissionMode::ReadOnly,
            effective: PermissionMode::ReadOnly,
            cause: PermissionModeCause::Person,
        }
    );
    replay.prompt("Continue.");
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn harness_widening_is_set_back_and_planning_is_ignored_as_a_mode() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        init("default"),
        emit("mode-status.ndjson"),
        set_mode("default"),
        mode_ack("default"),
        success(),
    ])
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, ThreadEvent::PermissionModeChanged { .. }))
            .cloned()
            .collect::<Vec<_>>(),
        [harness_mode(
            PermissionMode::FullAccess,
            PermissionMode::Ask
        )]
    );
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn claude_command_grants_answer_later_requests_with_once_only_options() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        tool("first"),
        allow("first"),
        tool("second"),
        allow("second"),
        tool("third"),
        allow("third"),
        success(),
    ])
    .await;
    replay.prompt(PROMPT);
    let (_, id, options) = expect_permission(&mut replay).await;
    let option = options
        .iter()
        .find(|option| option.kind == PermissionOptionKind::AllowAlways)
        .unwrap()
        .id
        .clone();
    let _ = replay
        .engine
        .answer_fixture_permission(Command::AnswerPermission {
            reviewed_through: None,
            request: None,
            thread: replay.thread.clone(),
            id,
            outcome: PermissionOutcome::Selected { option },
        });
    let events = replay.until_end().await;
    let grants: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            ThreadEvent::PermissionResolved {
                by: PermissionResolver::Grant,
                outcome: PermissionOutcome::Selected { option },
                ..
            } => Some(option.0.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(grants, ["allow_once", "allow_once"]);
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn native_accept_edits_asks_the_person_and_offers_no_file_grant() {
    let mut replay = Replay::start_with_mode(
        &[
            message(PROMPT),
            started("prompt"),
            frame(&json!({
                "type": "control_request", "request_id": "edit", "request": {
                    "subtype": "can_use_tool", "tool_use_id": "edit", "tool_name": "Edit",
                    "input": { "file_path": "notes.md" },
                },
            })),
            permission_denied("edit"),
            success(),
        ],
        PermissionMode::AcceptEdits,
        "acceptEdits",
    )
    .await;
    replay.prompt(PROMPT);
    let (_, id, options) = expect_permission(&mut replay).await;
    assert_eq!(
        options.iter().map(|option| option.kind).collect::<Vec<_>>(),
        [
            PermissionOptionKind::AllowOnce,
            PermissionOptionKind::RejectOnce
        ],
    );
    let _ = replay
        .engine
        .answer_fixture_permission(Command::AnswerPermission {
            reviewed_through: None,
            request: None,
            thread: replay.thread.clone(),
            id: id.clone(),
            outcome: PermissionOutcome::Selected {
                option: options[1].id.clone(),
            },
        });
    let events = replay.until_end().await;
    assert_eq!(
        events[0],
        ThreadEvent::PermissionResolved {
            id,
            outcome: PermissionOutcome::Selected {
                option: options[1].id.clone()
            },
            by: PermissionResolver::Person,
        }
    );
}

fn harness_mode(requested: PermissionMode, effective: PermissionMode) -> ThreadEvent {
    ThreadEvent::PermissionModeChanged {
        requested,
        effective,
        cause: PermissionModeCause::Harness,
    }
}

pub(super) fn init(mode: &str) -> Value {
    frame(&json!({ "type": "system", "subtype": "init", "permissionMode": mode }))
}

pub(super) fn initialization_report(mode: &str) -> Value {
    frame(&json!({
        "type": "control_response", "response": { "subtype": "success",
            "request_id": "avcode-initialize", "response": { "permissionMode": mode } },
    }))
}

pub(super) fn success() -> Value {
    frame(&json!({ "type": "result", "subtype": "success" }))
}

pub(super) fn tool(id: &str) -> Value {
    frame(&json!({
        "type": "control_request", "request_id": id, "request": {
            "subtype": "can_use_tool", "tool_use_id": id, "tool_name": "Bash",
            "input": { "command": "printf done" },
            "permission_suggestions": [{ "type": "addRules", "destination": "userSettings" }],
        },
    }))
}

pub(super) fn allow(id: &str) -> Value {
    json!({ "expect": {
        "type": "control_response", "response": {
            "request_id": id, "subtype": "success",
            "response": { "behavior": "allow", "updatedInput": { "command": "printf done" } },
        },
    } })
}

pub(super) fn set_mode(mode: &str) -> Value {
    json!({ "expect": {
        "type": "control_request", "request_id": "avcode-set-mode-{{modeRequest}}",
        "request": { "subtype": "set_permission_mode", "mode": mode },
    } })
}

pub(super) fn mode_ack(mode: &str) -> Value {
    frame(&json!({
        "type": "control_response", "response": {
            "request_id": "avcode-set-mode-{{modeRequest}}", "subtype": "success", "response": { "mode": mode },
        },
    }))
}
