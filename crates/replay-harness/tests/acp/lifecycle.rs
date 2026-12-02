use super::*;

fn load(directory: &Path) -> Value {
    expect(
        2,
        "session/load",
        &json!({"sessionId":SESSION,"cwd":directory,"mcpServers":[]}),
    )
}

#[tokio::test]
async fn reloads_a_saved_session_after_engine_restart_without_replaying_history_twice() {
    let mut replay =
        Replay::start(|dir| turn(dir, &[message("First answer."), completed(4)])).await;
    replay.prompt(PROMPT);
    let first = replay.until_end().await;
    assert_eq!(text(&first), "First answer.");
    assert_eq!(end(&first, StopReason::Completed), None);
    replay.engine.shutdown();

    let directory = replay.directory.path();
    let [set_mode, ack] = legacy_mode(3, "default");
    write_plan(
        directory,
        &[
            initialize(),
            recording("initialize"),
            load(directory),
            recording("load"),
            set_mode,
            ack,
            prompt(4, "Continue."),
            message("New answer."),
            completed(4),
        ],
    );
    (replay.engine, replay.events) = start(config(directory)).unwrap();
    replay.prompt("Continue.");
    let resumed = replay.until_end().await;
    assert_eq!(text(&resumed), "New answer.");
    assert!(!resumed.contains(&ThreadEvent::HarnessSessionReset));
    assert_eq!(end(&resumed, StopReason::Completed), None);
}

#[tokio::test]
async fn restarts_after_a_turn_crash_and_resets_a_missing_session_once() {
    let mut replay = Replay::start(|dir| {
        turn(
            dir,
            &[
                message("Before the crash."),
                json!({"stderr":"A private diagnostic\n"}),
                json!({"exit":23}),
            ],
        )
    })
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(text(&events), "Before the crash.");
    let failure = end(&events, StopReason::Failed).unwrap();
    assert!(failure.contains("exited"));
    assert!(!failure.contains("private diagnostic"));

    const REPLACEMENT: &str = "replacement";
    let dir = replay.directory.path();
    let missing = stdout(
        &json!({"jsonrpc":"2.0","id":2,"error":{"code":-32002,"message":"Resource not found"}}),
    );
    write_plan(
        dir,
        &[
            initialize(),
            recording("initialize"),
            load(dir),
            missing,
            expect(3, "session/new", &json!({"cwd":dir,"mcpServers":[]})),
            response(
                3,
                &json!({"sessionId":REPLACEMENT,"modes":{"currentModeId":"default",
            "availableModes":[{"id":"default","name":"Ask"}]}}),
            ),
            expect(
                4,
                "session/set_mode",
                &json!({"sessionId":REPLACEMENT,"modeId":"default"}),
            ),
            response(4, &json!({})),
            expect(
                5,
                "session/prompt",
                &json!({"sessionId":REPLACEMENT,"prompt":[{"type":"text","text":"Retry."}]}),
            ),
            completed(5),
        ],
    );
    replay.prompt("Retry.");
    let retry = replay.until_end().await;
    assert!(matches!(
        retry.as_slice(),
        [
            ThreadEvent::UserMessage { .. },
            ThreadEvent::EngineNotice { .. },
            ThreadEvent::HarnessSessionReset,
            ThreadEvent::TurnEnd { .. }
        ]
    ));
    assert_eq!(end(&retry, StopReason::Completed), None);
}

#[tokio::test]
async fn cancellation_before_the_prompt_keeps_the_saved_link_for_a_harness_without_load() {
    let mut replay = Replay::start(|dir| {
        let [set_mode, _] = legacy_mode(3, "default");
        vec![
            initialize(),
            recording("initialize"),
            create(dir),
            recording("new-session"),
            set_mode,
            json!({"write":{"path":"setting-mode","text":""}}),
            json!("hang"),
        ]
    })
    .await;
    replay.prompt(PROMPT);
    let dir = replay.directory.path();
    tokio::time::timeout(PATIENCE, async {
        while !dir.join("setting-mode").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    replay.cancel();
    let cancelled = replay.until_end().await;
    assert_eq!(end(&cancelled, StopReason::Cancelled), None);

    let dir = replay.directory.path();
    let [set_mode, ack] = legacy_mode(3, "default");
    write_plan(
        dir,
        &[
            initialize(),
            response(
                1,
                &json!({"protocolVersion":1,"agentCapabilities":{"loadSession":false}}),
            ),
            create(dir),
            recording("new-session"),
            set_mode,
            ack,
            prompt(4, "Try again."),
            completed(4),
        ],
    );
    replay.prompt("Try again.");
    let retry = replay.until_end().await;
    assert!(retry.contains(&ThreadEvent::HarnessSessionReset));
    assert_eq!(end(&retry, StopReason::Completed), None);
}

#[tokio::test]
async fn cancellation_during_mode_setup_keeps_a_process_that_replies_promptly() {
    let mut replay = Replay::start(|dir| {
        let [set, ack] = legacy_mode(5, "default");
        let mut steps = vec![
            initialize(),
            response(1, &json!({"protocolVersion":1})),
            create(dir),
            recording("new-session"),
        ];
        steps.extend(legacy_mode(3, "default"));
        steps.extend([
            prompt(4, PROMPT),
            completed(4),
            set,
            json!({"write":{"path":"setting-mode","text":""}}),
            json!({"wait_file":"mode-ack"}),
            ack,
        ]);
        steps.extend(legacy_mode(6, "default"));
        steps.extend([prompt(7, "Continue."), completed(7)]);
        steps
    })
    .await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    replay.prompt("Cancel me.");
    assert!(matches!(
        replay.event().await,
        ThreadEvent::UserMessage { text } if text == "Cancel me."
    ));
    wait_for_file(&replay.directory.path().join("setting-mode")).await;
    replay.cancel();
    // This command reaches the thread task after the cancellation.
    replay.prompt("Is the turn still waiting for the mode reply?");
    let event = loop {
        let event = next(&mut replay.events).await;
        if let EngineEvent::Thread { entry, .. } = &event
            && matches!(entry.event, ThreadEvent::TurnContext { .. })
        {
            assert_eq!(entry.seq, replay.next_seq);
            replay.next_seq = replay.next_seq.next();
            continue;
        }
        break event;
    };
    assert!(
        matches!(
            event,
            EngineEvent::CommandRejected {
                kind: avcode_events::RejectionKind::TurnRunning,
                ..
            }
        ),
        "{event:?}"
    );
    std::fs::write(replay.directory.path().join("mode-ack"), []).unwrap();
    assert_eq!(end(&replay.until_end().await, StopReason::Cancelled), None);
    replay.prompt("Continue.");
    let events = replay.until_end().await;
    assert!(!events.contains(&ThreadEvent::HarnessSessionReset));
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn refusing_an_idle_permission_then_exiting_keeps_the_saved_session() {
    let mut replay = Replay::start(|dir| turn(dir, &[
        json!({"lock":"idle.lock"}),
        completed(4),
        json!({"wait_file":"idle"}),
        recording("permission-allow"),
        json!({"expect":{"jsonrpc":"2.0","id":"permission-1","result":{"outcome":{"outcome":"cancelled"}}}}),
        json!({"write":{"path":"permission-replied","text":""}}),
        json!({"exit":1}),
    ])).await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    let dir = replay.directory.path();
    let lock = std::fs::File::open(dir.join("idle.lock")).unwrap();
    assert!(lock.try_lock().is_err());
    let [set, ack] = legacy_mode(3, "default");
    write_plan(
        dir,
        &[
            initialize(),
            recording("initialize"),
            load(dir),
            recording("load"),
            set,
            ack,
            prompt(4, "Continue."),
            message("Saved session."),
            completed(4),
        ],
    );
    std::fs::write(dir.join("idle"), []).unwrap();
    let id = loop {
        if let ThreadEvent::PermissionRequest { id, .. } = replay.event().await {
            break id;
        }
    };
    replay
        .engine
        .answer_fixture_permission(Command::AnswerPermission {
            thread: replay.thread.clone(),
            request: None,
            id,
            reviewed_through: None,
            outcome: avcode_events::PermissionOutcome::Cancelled,
        })
        .unwrap();
    assert!(matches!(
        replay.event().await,
        ThreadEvent::PermissionResolved { .. }
    ));
    wait_for_file(&replay.directory.path().join("permission-replied")).await;
    tokio::time::timeout(PATIENCE, async {
        while lock.try_lock().is_err() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    replay.prompt("Continue.");
    let events = replay.until_end().await;
    assert_eq!(text(&events), "Saved session.");
    assert!(!events.contains(&ThreadEvent::HarnessSessionReset));
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn a_request_cancelled_error_keeps_the_process() {
    let mut replay = Replay::start(|dir| {
        let mut steps = turn(dir, &[
            message("Ready."),
            json!({"expect":{"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":SESSION}}}),
            recording("cancelled-error"),
        ]);
        steps.extend(legacy_mode(5, "default"));
        steps.extend([prompt(6, "More."), recording("follow-up")]);
        steps
    }).await;
    modes::ready(&mut replay).await;
    replay.cancel();
    assert_eq!(end(&replay.until_end().await, StopReason::Cancelled), None);
    replay.prompt("More.");
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn a_reply_after_the_harness_receives_cancel_keeps_the_process() {
    let mut replay = Replay::start(|dir| {
        let mut steps = turn(dir, &[
            message("Ready."),
            json!({"expect":{"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":SESSION}}}),
            // A normal result can race an interrupt. Send it only once the
            // replay has received the cancellation on the wire.
            completed(4),
        ]);
        steps.extend(legacy_mode(5, "default"));
        steps.extend([prompt(6, "More."), recording("follow-up")]);
        steps
    }).await;
    modes::ready(&mut replay).await;
    replay.cancel();
    assert_eq!(end(&replay.until_end().await, StopReason::Cancelled), None);
    replay.prompt("More.");
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn a_harness_exit_reports_login_or_usage_limit_without_stderr() {
    for (stderr, reason, expected) in [
        (
            "Please sign in to read PRIVATE FILE",
            StopReason::Failed,
            Some(
                "Antigravity requires authentication. Sign in using the Antigravity CLI, then retry.",
            ),
        ),
        (
            "Usage limit reached for PRIVATE ACCOUNT",
            StopReason::UsageLimit,
            None,
        ),
    ] {
        let mut replay =
            Replay::start(|dir| turn(dir, &[json!({"stderr": stderr}), json!({"exit":23})])).await;
        replay.prompt(PROMPT);
        assert_eq!(end(&replay.until_end().await, reason), expected);
    }
}

#[tokio::test]
async fn oversized_stdout_stops_the_turn() {
    let mut replay = Replay::start(|dir| {
        turn(
            dir,
            &[
                json!({"repeat":{"text":"x","count":1024*1024 + 1}}),
                json!({"stdout":"\n"}),
            ],
        )
    })
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(
        end(&events, StopReason::Failed),
        Some("Antigravity stdout line exceeded 1 MiB")
    );
}

#[tokio::test]
async fn a_harness_that_ignores_cancel_is_stopped_with_its_descendants() {
    let mut replay = Replay::start(|dir| turn(dir, &[
        json!({"lock":"leader.lock"}),
        json!({"spawn_descendant":{"path":"descendant.lock","ignore_term":true}}),
        message("Ready."),
        json!({"expect":{"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":SESSION}}}),
        json!({"write":{"path":"received-cancel","text":""}}),
        json!("hang"),
    ])).await;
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
    let locks = ["leader.lock", "descendant.lock"]
        .map(|file| std::fs::File::open(replay.directory.path().join(file)).unwrap());
    assert!(locks.iter().all(|lock| lock.try_lock().is_err()));
    replay.cancel();
    wait_for_file(&replay.directory.path().join("received-cancel")).await;
    end(&replay.until_end().await, StopReason::Cancelled);
    tokio::time::timeout(PATIENCE, async {
        for lock in locks {
            while lock.try_lock().is_err() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    })
    .await
    .unwrap();
}
