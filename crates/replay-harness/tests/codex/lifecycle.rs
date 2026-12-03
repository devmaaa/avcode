//! Exercises cancellation, process failure and durable harness session ids.

use super::*;

#[tokio::test]
async fn rejected_interrupt_still_waits_for_root_completion_then_resumes_by_id() {
    let mut resumed = handshake();
    resumed.extend(open("workspace-write", "untrusted", "user", Some(SESSION)));
    resumed.extend([turn(3, "Continue."), emit("answer.ndjson")]);
    let (before, after) = split("interrupted.ndjson", "turn/completed", false);
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        json!({"replace_plan":plan(&resumed)}),
        before,
        interrupt(4),
        frame(&json!({"id":4,"error":{"code":-32600,"message":"different interrupt error"}})),
        after,
    ])
    .await;
    replay.prompt(PROMPT);
    wait_for_message(&mut replay).await;
    replay.cancel();
    assert_eq!(end(&replay.until_end().await, StopReason::Cancelled), None);

    replay.prompt("Continue.");
    let events = replay.until_end().await;
    assert_eq!(text(&events), "Hello, world.");
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn narrowing_a_live_turn_interrupts_and_reopens_in_the_narrower_mode() {
    let mut second = handshake();
    second.extend(open("read-only", "never", "user", Some(SESSION)));
    second.extend([
        turn_with(
            3,
            SESSION,
            "Continue.",
            "never",
            "user",
            json!({"type":"readOnly","networkAccess":false}),
        ),
        emit("answer.ndjson"),
    ]);
    let (before, after) = split("interrupted.ndjson", "turn/completed", false);
    let mut replay = Replay::with_mode(
        "danger-full-access",
        "never",
        "user",
        PermissionMode::FullAccess,
        &[
            turn_with(
                3,
                SESSION,
                PROMPT,
                "never",
                "user",
                json!({"type":"dangerFullAccess"}),
            ),
            json!({"replace_plan":plan(&second)}),
            before,
            interrupt(4),
            after,
        ],
    )
    .await;
    replay.prompt(PROMPT);
    wait_for_message(&mut replay).await;
    let _ = replay.engine.send(Command::SetPermissionMode {
        request: None,
        thread: replay.thread.clone(),
        mode: PermissionMode::ReadOnly,
    });
    assert_eq!(end(&replay.until_end().await, StopReason::Cancelled), None);
    replay.prompt("Continue.");
    let resumed = replay.until_end().await;
    assert_eq!(end(&resumed, StopReason::Completed), None);
    assert_eq!(text(&resumed), "Hello, world.");
}

#[tokio::test]
async fn a_crash_during_a_turn_reports_a_safe_error_and_resumes() {
    let mut second = handshake();
    second.extend(open("workspace-write", "untrusted", "user", Some(SESSION)));
    second.extend([turn(3, "After crash."), emit("answer.ndjson")]);
    let (before, _) = split("interrupted.ndjson", "turn/completed", false);
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        json!({"replace_plan":plan(&second)}),
        before,
        json!({"stderr":"private diagnostic\n"}),
        json!({"exit":23}),
    ])
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(text(&events), "Starting.");
    let detail = end(&events, StopReason::Failed).unwrap();
    assert!(detail.contains("Codex process exited"));
    assert!(!detail.contains("private diagnostic"));

    replay.prompt("After crash.");
    let events = replay.until_end().await;
    assert_eq!(end(&events, StopReason::Completed), None);
    assert_eq!(text(&events), "Hello, world.");
}

#[tokio::test]
async fn a_saved_harness_session_resumes_after_engine_restart() {
    let replay = Replay::start(&[turn(3, PROMPT), emit("answer.ndjson")]).await;
    let mut replay = replay;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    restart(&mut replay, "Continue.", false).await;
}

#[tokio::test]
async fn a_missing_saved_session_is_reset_before_the_new_turn() {
    let mut replay = Replay::start(&[turn(3, PROMPT), emit("answer.ndjson")]).await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    restart(&mut replay, "Continue.", true).await;
}

async fn restart(replay: &mut Replay, prompt: &str, missing: bool) {
    replay.engine.shutdown();
    let mut steps = handshake();
    let mut opened = open("workspace-write", "untrusted", "user", Some(SESSION));
    if missing {
        opened[1] = frame(
            &json!({"id":2,"error":{"code":-32600,"message":"no rollout found for thread id codex-thread"}}),
        );
    }
    steps.extend(opened);
    if missing {
        let mut created = open("workspace-write", "untrusted", "user", None);
        created[0]["expect"]["id"] = json!(3);
        created[1] = open_reply(
            3,
            "replacement",
            "untrusted",
            "user",
            &json!({
                "type":"workspaceWrite","writableRoots":[],"networkAccess":false,
                "excludeTmpdirEnvVar":true,"excludeSlashTmp":true,
            }),
        );
        steps.extend(created);
        let mut next_turn = turn(4, prompt);
        next_turn["expect"]["params"]["threadId"] = json!("replacement");
        steps.extend([next_turn, turn_reply(4, "new-turn"), frame(&json!({
            "method":"turn/completed","params":{"threadId":"replacement","turn":{"id":"new-turn","status":"completed"}},
        }))]);
    } else {
        steps.extend([turn(3, prompt), emit("answer.ndjson")]);
    }
    write_plan(replay.directory.path(), &steps);
    (replay.engine, replay.events) = open_engine(replay.directory.path());
    replay.prompt(prompt);
    let events = replay.until_end().await;
    assert_eq!(end(&events, StopReason::Completed), None);
    assert_eq!(
        events
            .iter()
            .filter(|event| **event == ThreadEvent::HarnessSessionReset)
            .count(),
        usize::from(missing)
    );
    if missing {
        assert_eq!(events[1], ThreadEvent::HarnessSessionReset);
    } else {
        assert_eq!(text(&events), "Hello, world.");
    }
}

#[tokio::test]
async fn an_oversized_line_ends_the_turn() {
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        json!({"repeat":{"text":"x","count":1024*1024+1}}),
    ])
    .await;
    replay.prompt(PROMPT);
    assert!(
        end(&replay.until_end().await, StopReason::Failed)
            .unwrap()
            .contains("larger than 1 MiB")
    );
}

#[tokio::test]
async fn stopping_the_process_group_kills_a_descendant_that_ignores_term() {
    let (before, _) = split("interrupted.ndjson", "turn/completed", false);
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        json!({"spawn_descendant":{"path":"descendant.lock","ignore_term":true}}),
        before,
        interrupt(4),
        json!("hang"),
    ])
    .await;
    replay.prompt(PROMPT);
    wait_for_message(&mut replay).await;
    let lock = std::fs::File::open(replay.directory.path().join("descendant.lock")).unwrap();
    assert!(lock.try_lock().is_err());

    replay.cancel();
    assert_eq!(end(&replay.until_end().await, StopReason::Cancelled), None);
    tokio::time::timeout(PATIENCE, async {
        while lock.try_lock().is_err() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_rejected_request_reports_only_a_safe_diagnostic() {
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        frame(&json!({"id":3,"error":{"code":-32602,"message":"PRIVATE raw diagnostic"}})),
    ])
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    let detail = end(&events, StopReason::Failed).unwrap();
    assert!(detail.contains("rejected turn/start"));
    assert!(!detail.contains("PRIVATE"));
}

#[tokio::test]
async fn stderr_diagnostics_are_classified_without_showing_raw_text() {
    for (diagnostic, expected) in [
        ("not signed in", "Sign in with the Codex CLI"),
        ("limit reached", "usage or rate limit"),
    ] {
        let mut replay = Replay::start(&[
            turn(3, PROMPT),
            json!({"stderr":format!("PRIVATE {diagnostic}\n")}),
            json!({"exit":1}),
        ])
        .await;
        replay.prompt(PROMPT);
        let events = replay.until_end().await;
        let detail = end(&events, StopReason::Failed).unwrap();
        assert!(detail.contains(expected), "{detail}");
        assert!(!detail.contains("PRIVATE"));
    }
}

async fn wait_for_message(replay: &mut Replay) {
    loop {
        match replay.event().await {
            ThreadEvent::MessageChunk { text } => {
                assert_eq!(text, "Starting.");
                return;
            }
            ThreadEvent::TurnEnd { .. } => panic!("the replay ended before emitting a chunk"),
            _ => {}
        }
    }
}

#[tokio::test]
async fn a_startup_launcher_failure_reports_safe_guidance_through_the_thread() {
    let mut replay = Replay::with_plan(PermissionMode::Ask, &[
        json!({"stderr":"Error: Missing optional dependency @openai/codex-darwin-arm64 at /private/package\n"}),
        json!({"exit":1}),
    ]).await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    let detail = end(&events, StopReason::Failed).unwrap();
    assert!(detail.contains("native package"), "{detail}");
    assert!(!detail.contains("/private/"));
}

#[tokio::test]
async fn a_silent_harness_times_out_before_the_first_turn_starts() {
    let mut replay = Replay::start(&[turn(3, PROMPT), json!("hang")]).await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(
        end(&events, StopReason::Failed)
            .unwrap()
            .contains("did not respond to turn/start")
    );
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn stop_and_shutdown_release_the_detached_descendants_lock_only() {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;

    for stop in [true, false] {
        let (before, _) = split("interrupted.ndjson", "turn/completed", false);
        let mut replay = Replay::start(&[
            turn(3, PROMPT),
            json!({"spawn_descendant":{"path":"detached.lock","ignore_term":true,"detached":true}}),
            before,
            interrupt(4),
            json!("hang"),
        ])
        .await;
        let mut unrelated = tokio::process::Command::new("/bin/sleep");
        unrelated.as_std_mut().process_group(0);
        let mut unrelated = unrelated
            .arg("30")
            .stdout(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();

        replay.prompt(PROMPT);
        wait_for_message(&mut replay).await;
        let lock = std::fs::File::open(replay.directory.path().join("detached.lock")).unwrap();
        assert!(lock.try_lock().is_err());
        if stop {
            replay.cancel();
            assert_eq!(end(&replay.until_end().await, StopReason::Cancelled), None);
        }
        let mut engine = Some(replay.engine);
        if !stop {
            drop(engine.take());
        }
        let released = tokio::time::timeout(Duration::from_secs(2), async {
            while lock.try_lock().is_err() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(unrelated.try_wait().unwrap().is_none());
        unrelated.kill().await.unwrap();
        if released.is_err() {
            let pid = std::fs::read_to_string(replay.directory.path().join("detached.lock"))
                .unwrap()
                .trim()
                .parse::<i32>()
                .unwrap();
            let _ = rustix::process::kill_process(
                rustix::process::Pid::from_raw(pid).unwrap(),
                rustix::process::Signal::KILL,
            );
        }
        assert!(released.is_ok(), "the owned detached process kept the lock");
    }
}
