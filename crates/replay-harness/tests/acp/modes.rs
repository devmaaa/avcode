use avcode_events::PermissionModeCause;

use super::*;

fn config_option(current: &str) -> Value {
    json!({"configOptions":[{
        "id":"permission","name":"Permission","category":"mode","type":"select",
        "currentValue":current,"options":[{"value":"default","name":"Ask"}],
    }]})
}

fn set_mode(mode: &str) -> Value {
    expect(
        5,
        "session/set_mode",
        &json!({"sessionId":SESSION,"modeId":mode}),
    )
}

pub(super) fn narrow(replay: &Replay) {
    let _ = replay.engine.send(Command::SetPermissionMode {
        request: None,
        thread: replay.thread.clone(),
        mode: PermissionMode::Ask,
    });
}

pub(super) async fn ready(replay: &mut Replay) {
    replay.prompt(PROMPT);
    assert!(matches!(
        replay.event().await,
        ThreadEvent::UserMessage { .. }
    ));
    assert_eq!(
        replay.event().await,
        ThreadEvent::MessageChunk {
            text: "Ready.".into()
        }
    );
}

#[tokio::test]
async fn reports_the_requested_and_effective_modes_when_the_harness_only_offers_ask() {
    let mut replay = Replay::start_in(
        |dir| {
            let mut session = config_option("default");
            session["sessionId"] = json!(SESSION);
            vec![
                initialize(),
                recording("initialize"),
                create(dir),
                response(2, &session),
                expect(
                    3,
                    "session/set_config_option",
                    &json!({"sessionId":SESSION,"configId":"permission","value":"default"}),
                ),
                response(3, &config_option("default")),
                prompt(4, PROMPT),
                completed(4),
            ]
        },
        PermissionMode::AutoReview,
    )
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(events.contains(&ThreadEvent::PermissionModeChanged {
        requested: PermissionMode::AutoReview,
        effective: PermissionMode::Ask,
        cause: PermissionModeCause::Harness,
    }));
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn an_announced_wider_mode_is_logged_and_set_back_during_the_turn() {
    let mut replay = Replay::start(|dir| {
        let mut steps = turn(
            dir,
            &[update(
                &json!({"sessionUpdate":"current_mode_update","currentModeId":"auto"}),
            )],
        );
        steps.extend(legacy_mode(5, "default"));
        steps.extend([message("After restoring Ask."), completed(4)]);
        steps
    })
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(events.contains(&ThreadEvent::PermissionModeChanged {
        requested: PermissionMode::AutoReview,
        effective: PermissionMode::Ask,
        cause: PermissionModeCause::Harness,
    }));
    assert_eq!(text(&events), "After restoring Ask.");
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn an_announced_unknown_legacy_mode_is_set_back_to_ask() {
    let mut replay = Replay::start(|dir| {
        let mut steps = turn(dir, &[recording("unknown-legacy-mode")]);
        steps.extend(legacy_mode(5, "default"));
        steps.extend([message("After restoring Ask."), completed(4)]);
        steps
    })
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(events.contains(&ThreadEvent::PermissionModeChanged {
        requested: PermissionMode::Ask,
        effective: PermissionMode::Ask,
        cause: PermissionModeCause::Harness,
    }));
    assert_eq!(text(&events), "After restoring Ask.");
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn an_announced_unknown_config_mode_is_set_back_to_ask() {
    let mut replay = Replay::start(|dir| {
        let mut session = config_option("default");
        session["sessionId"] = json!(SESSION);
        let setting = |id| {
            expect(
                id,
                "session/set_config_option",
                &json!({"sessionId":SESSION,"configId":"permission","value":"default"}),
            )
        };
        vec![
            initialize(),
            recording("initialize"),
            create(dir),
            response(2, &session),
            setting(3),
            response(3, &config_option("default")),
            prompt(4, PROMPT),
            recording("unknown-config-mode"),
            setting(5),
            response(5, &config_option("default")),
            completed(4),
        ]
    })
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn full_access_is_recorded_as_auto_review() {
    let mut replay = Replay::start_in(
        |dir| {
            [
                initialize(),
                recording("initialize"),
                create(dir),
                recording("new-session"),
            ]
            .into_iter()
            .chain(legacy_mode(3, "auto"))
            .chain([prompt(4, PROMPT), completed(4)])
            .collect()
        },
        PermissionMode::FullAccess,
    )
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(events.contains(&ThreadEvent::PermissionModeChanged {
        requested: PermissionMode::FullAccess,
        effective: PermissionMode::AutoReview,
        cause: PermissionModeCause::Harness,
    }));
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn a_prompt_that_finishes_before_the_mode_reply_keeps_its_process() {
    let mut replay = Replay::start_in(
        |dir| {
            let mut steps = [
                initialize(),
                recording("initialize"),
                create(dir),
                recording("new-session"),
            ]
            .into_iter()
            .chain(legacy_mode(3, "accept-edits"))
            .chain([
                prompt(4, PROMPT),
                message("Ready."),
                set_mode("default"),
                completed(4),
                json!({"write":{"path":"prompt-answered","text":""}}),
                json!({"wait_file":"mode-ack"}),
                response(5, &json!({})),
            ])
            .collect::<Vec<_>>();
            // The thread task reapplies the changed mode when the turn ends.
            steps.extend(legacy_mode(6, "default"));
            steps.extend(legacy_mode(7, "default"));
            steps.extend([prompt(8, "More."), completed(8)]);
            steps
        },
        PermissionMode::AcceptEdits,
    )
    .await;
    ready(&mut replay).await;
    narrow(&replay);
    assert_eq!(
        replay.event().await,
        ThreadEvent::PermissionModeChanged {
            requested: PermissionMode::Ask,
            effective: PermissionMode::Ask,
            cause: PermissionModeCause::Person,
        }
    );
    wait_for_file(&replay.directory.path().join("prompt-answered")).await;
    replay.prompt("Is the first turn still settling?");
    let event = next(&mut replay.events).await;
    assert!(
        matches!(
            event,
            EngineEvent::CommandRejected {
                kind: avcode_events::RejectionKind::TurnRunning,
                ..
            }
        ),
        "{event:?}",
    );
    std::fs::write(replay.directory.path().join("mode-ack"), []).unwrap();
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    replay.prompt("More.");
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn refuses_to_prompt_when_no_advertised_mode_is_as_narrow_as_ask() {
    let mut replay = Replay::start(|dir| vec![
        initialize(), recording("initialize"), create(dir),
        response(2, &json!({"sessionId":SESSION,"modes":{"currentModeId":"auto","availableModes":[{"id":"auto","name":"Auto"}]}})),
    ]).await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(
        end(&events, StopReason::Failed),
        Some("Antigravity did not offer the requested permission mode or a narrower one")
    );
}

#[tokio::test]
async fn a_contradictory_mode_notification_prevents_the_first_prompt() {
    let mut replay = Replay::start(|dir| {
        let [set_mode, ack] = legacy_mode(3, "default");
        vec![
            initialize(),
            recording("initialize"),
            create(dir),
            recording("new-session"),
            set_mode,
            update(&json!({"sessionUpdate":"current_mode_update","currentModeId":"auto"})),
            ack,
        ]
    })
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(
        end(&events, StopReason::Failed),
        Some("Antigravity did not confirm the ACP permission mode avcode requested")
    );
}
