//! When a Claude process can be kept after a turn.

use super::modes::{init, set_mode, success, tool};
use super::*;

fn status(mode: &str) -> Value {
    frame(&json!({ "type": "system", "subtype": "status", "permissionMode": mode }))
}

fn interrupt_result() -> Value {
    frame(&json!({ "type": "result", "subtype": "error_interrupted" }))
}

fn interrupt_ack() -> Value {
    frame(&json!({
        "type": "control_response",
        "response": { "request_id": "avcode-interrupt-{{prompt}}", "subtype": "success" },
    }))
}

fn leader_lock(replay: &Replay) -> std::fs::File {
    let lock = std::fs::File::open(replay.directory.path().join("leader.lock")).unwrap();
    assert!(lock.try_lock().is_err());
    lock
}

fn narrow(replay: &Replay) {
    let _ = replay.engine.send(Command::SetPermissionMode {
        request: None,
        thread: replay.thread.clone(),
        mode: PermissionMode::ReadOnly,
    });
}

#[tokio::test]
async fn mode_reports_during_interrupt_retire_the_process() {
    for report in [status("acceptEdits"), init("acceptEdits")] {
        let mut replay = Replay::start(&[
            message(PROMPT),
            started("prompt"),
            json!({ "lock": "leader.lock" }),
            tool("pending"),
            interrupt(),
            report,
            interrupt_result(),
            interrupt_ack(),
        ])
        .await;
        replay.prompt(PROMPT);
        expect_permission(&mut replay).await;
        let lock = leader_lock(&replay);
        replay.cancel();
        assert_eq!(end(&replay.until_end().await, StopReason::Cancelled), None);
        wait_for(|| lock.try_lock().is_ok()).await;

        let session = saved_id(replay.directory.path());
        write_plan(
            replay.directory.path(),
            &[message("Resume."), started("prompt"), success()],
            Some(&session),
        );
        replay.prompt("Resume.");
        assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    }
}

#[tokio::test]
async fn a_narrowing_during_interrupt_retires_the_process() {
    let mut replay = Replay::start_with_mode(
        &[
            message(PROMPT),
            started("prompt"),
            json!({ "lock": "leader.lock" }),
            tool("pending"),
            interrupt(),
            write("interrupt-received", "yes"),
            json!({ "wait_file": "finish-interrupt" }),
            interrupt_result(),
            interrupt_ack(),
        ],
        PermissionMode::FullAccess,
        "bypassPermissions",
    )
    .await;
    replay.prompt(PROMPT);
    expect_permission(&mut replay).await;
    let lock = leader_lock(&replay);
    replay.cancel();
    wait_for(|| replay.directory.path().join("interrupt-received").exists()).await;
    narrow(&replay);
    loop {
        if matches!(
            replay.event().await,
            ThreadEvent::PermissionModeChanged {
                effective: PermissionMode::ReadOnly,
                ..
            }
        ) {
            break;
        }
    }
    std::fs::write(replay.directory.path().join("finish-interrupt"), "").unwrap();
    assert_eq!(end(&replay.until_end().await, StopReason::Cancelled), None);
    wait_for(|| lock.try_lock().is_ok()).await;
}

#[tokio::test]
async fn a_mode_change_reported_while_idle_stops_the_process() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        json!({ "lock": "leader.lock" }),
        success(),
        json!({ "wait_file": "report-mode" }),
        status("bypassPermissions"),
    ])
    .await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    let lock = leader_lock(&replay);
    std::fs::write(replay.directory.path().join("report-mode"), "").unwrap();
    wait_for(|| lock.try_lock().is_ok()).await;
}

#[tokio::test]
async fn a_failed_idle_narrowing_stops_the_process() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        json!({ "lock": "leader.lock" }),
        success(),
        set_mode("dontAsk"),
        frame(&json!({
            "type": "control_response",
            "response": { "request_id": "avcode-set-mode-{{modeRequest}}", "subtype": "error" },
        })),
    ])
    .await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    let lock = leader_lock(&replay);
    narrow(&replay);
    assert!(matches!(
        replay.event().await,
        ThreadEvent::PermissionModeChanged {
            effective: PermissionMode::ReadOnly,
            ..
        }
    ));
    assert!(matches!(
        next(&mut replay.events).await,
        EngineEvent::CommandRejected {
            kind: avcode_events::RejectionKind::PermissionModeUnsupported,
            ..
        }
    ));
    wait_for(|| lock.try_lock().is_ok()).await;
}

#[tokio::test]
async fn a_mode_reply_can_follow_more_frames_than_the_turn_queue_holds() {
    let delta = |text: &str| {
        format!(
            "{}\n",
            json!({
                "type":"stream_event", "event":{"type":"content_block_delta","index":0,
                    "delta":{"type":"text_delta","text":text}}
            })
        )
    };
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        frame(
            &json!({"type":"stream_event","event":{"type":"content_block_start",
            "index":0,"content_block":{"type":"text","text":"start "}}}),
        ),
        set_mode("dontAsk"),
        json!({"repeat":{"text":delta("ab"),"count":2100}}),
        json!({"stdout":delta("middle")}),
        json!({"repeat":{"text":delta("cd"),"count":2100}}),
        json!({"stdout":delta("end")}),
        modes::mode_ack("dontAsk"),
        success(),
    ])
    .await;
    replay.prompt(PROMPT);
    loop {
        if matches!(replay.event().await, ThreadEvent::MessageChunk { ref text } if text == "start ")
        {
            break;
        }
    }
    narrow(&replay);
    let events = replay.until_end().await;
    assert_eq!(end(&events, StopReason::Completed), None);
    assert_eq!(
        text(&events),
        format!("{}middle{}end", "ab".repeat(2100), "cd".repeat(2100))
    );
}

#[tokio::test]
async fn a_mode_reply_behind_six_hundred_thousand_frames_still_confirms() {
    let delta = |text: &str| {
        format!(
            "{}\n",
            json!({
                "type":"stream_event", "event":{"type":"content_block_delta","index":0,
                    "delta":{"type":"text_delta","text":text}}
            })
        )
    };
    let count = 600_000;
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        frame(
            &json!({"type":"stream_event","event":{"type":"content_block_start",
            "index":0,"content_block":{"type":"text","text":"start "}}}),
        ),
        set_mode("dontAsk"),
        json!({"repeat":{"text":delta("ab"),"count":count}}),
        modes::mode_ack("dontAsk"),
        success(),
    ])
    .await;
    replay.prompt(PROMPT);
    loop {
        if matches!(replay.event().await, ThreadEvent::MessageChunk { ref text } if text == "start ")
        {
            break;
        }
    }
    narrow(&replay);
    let events = tokio::time::timeout(Duration::from_secs(300), replay.until_end())
        .await
        .unwrap();
    assert_eq!(end(&events, StopReason::Completed), None);
    assert_eq!(text(&events), "ab".repeat(count));
}
