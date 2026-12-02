//! Replay scenarios that exercise turn boundaries and process lifetime.

use super::*;

fn permission_request(id: &str, tool: &str) -> Value {
    frame(&json!({
        "type": "control_request", "request_id": id,
        "request": { "subtype": "can_use_tool", "tool_name": "Bash",
            "tool_use_id": tool, "input": { "command": "printf done" } },
    }))
}

pub(super) fn permission_denied(id: &str) -> Value {
    json!({ "expect": {
        "type": "control_response", "response": { "request_id": id, "subtype": "success",
            "response": { "behavior": "deny", "message": "Permission was rejected in avcode." } },
    } })
}

fn success() -> Value {
    frame(&json!({ "type": "result", "subtype": "success" }))
}

#[tokio::test]
async fn idle_permissions_are_denied_and_queued_prompts_do_not_own_wake_output() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        emit("follow-up.ndjson"),
        permission_request("idle", "idle-tool"),
        permission_denied("idle"),
        write("denied", ""),
        offer("My next prompt.", "second"),
        frame(&json!({
            "type": "command_lifecycle", "command_uuid": "{{second}}", "state": "queued",
        })),
        emit("wake.ndjson"),
        frame(&json!({
            "type": "user", "uuid": "{{second}}", "isReplay": true, "parent_tool_use_id": null,
            "message": { "role": "user", "content": "My next prompt." },
        })),
        frame(&json!({
            "type": "result", "subtype": "success", "origin": { "kind": "task-notification" },
        })),
        write("prompt-ids", "{{prompt}} {{second}}"),
        emit("follow-up.ndjson"),
    ])
    .await;

    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    wait_for(|| replay.directory.path().join("denied").exists()).await;
    replay.prompt("My next prompt.");
    let events = replay.until_end().await;
    assert_eq!(text(&events), "Same harness session.");
    assert_eq!(end(&events, StopReason::Completed), None);
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, ThreadEvent::PermissionRequest { .. }))
    );
    let ids = std::fs::read_to_string(replay.directory.path().join("prompt-ids")).unwrap();
    assert_ne!(
        ids.split_once(' ').unwrap().0,
        ids.split_once(' ').unwrap().1
    );
}

#[tokio::test]
async fn withdraw_closes_the_permission_before_the_turn_ends() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        permission_request("withdrawn", "tool"),
        json!({ "wait_file": "withdraw" }),
        emit("permission-withdrawn.ndjson"),
        json!({ "wait_file": "finish" }),
        success(),
    ])
    .await;
    replay.prompt(PROMPT);
    let (_, id, _) = expect_permission(&mut replay).await;
    std::fs::write(replay.directory.path().join("withdraw"), []).unwrap();
    assert_eq!(
        replay.event().await,
        ThreadEvent::PermissionResolved {
            id,
            outcome: PermissionOutcome::Cancelled,
            by: PermissionResolver::Person,
        }
    );
    std::fs::write(replay.directory.path().join("finish"), []).unwrap();
    let rest = replay.until_end().await;
    assert_eq!(end(&rest, StopReason::Completed), None);
    assert!(
        rest.iter()
            .any(|event| matches!(event, ThreadEvent::ToolCallUpdate(update)
        if update.id.0 == "tool" && update.status == Some(ToolStatus::Stopped)))
    );
}

#[tokio::test]
async fn cancelling_a_pending_permission_preserves_the_process_after_ack_and_result() {
    let finish = tempfile::NamedTempFile::new().unwrap();
    finish.as_file().lock().unwrap();
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        permission_request("pending", "tool"),
        interrupt(),
        json!({ "lock": finish.path() }),
        frame(&json!({
            "type": "result", "subtype": "error_interrupted", "terminal_reason": "aborted_tools",
        })),
        frame(&json!({
            "type": "control_response", "response": { "request_id": "avcode-interrupt-{{prompt}}",
                "subtype": "success", "response": {} },
        })),
        offer("Next.", "second"),
        started("second"),
        emit("follow-up.ndjson"),
    ])
    .await;
    replay.prompt(PROMPT);
    let (_, id, options) = expect_permission(&mut replay).await;
    replay.cancel();
    let _ = replay
        .engine
        .answer_fixture_permission(Command::AnswerPermission {
            reviewed_through: None,
            request: Some(RequestId(2)),
            thread: replay.thread.clone(),
            id: id.clone(),
            outcome: PermissionOutcome::Selected {
                option: options[0].id.clone(),
            },
        });
    assert_eq!(replay.event().await, ThreadEvent::TurnStopRequested);
    assert_eq!(
        replay.event().await,
        ThreadEvent::PermissionResolved {
            id,
            outcome: PermissionOutcome::Cancelled,
            by: PermissionResolver::Person,
        }
    );
    // Observe the late answer before allowing the harness to finish the turn.
    assert!(matches!(
        next(&mut replay.events).await,
        EngineEvent::CommandRejected {
            request: Some(RequestId(2)),
            kind: avcode_events::RejectionKind::PermissionNotWaiting,
            ..
        }
    ));
    finish.as_file().unlock().unwrap();
    assert_eq!(end(&replay.until_end().await, StopReason::Cancelled), None);
    replay.prompt("Next.");
    let events = replay.until_end().await;
    assert_eq!(text(&events), "Same harness session.");
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn subagent_permission_updates_the_tool_from_its_tagged_result() {
    let (before, after) = split_session("subagent-permission.ndjson", "control_request", true);
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        before,
        permission_denied("child-permission"),
        after,
    ])
    .await;
    replay.prompt(PROMPT);
    let (tool, id, options) = expect_permission(&mut replay).await;
    assert_eq!(tool.id.0, "child-tool");
    let _ = replay
        .engine
        .answer_fixture_permission(Command::AnswerPermission {
            reviewed_through: None,
            request: None,
            thread: replay.thread.clone(),
            id,
            outcome: PermissionOutcome::Selected {
                option: options
                    .iter()
                    .find(|option| option.kind == PermissionOptionKind::RejectOnce)
                    .unwrap()
                    .id
                    .clone(),
            },
        });
    let events = replay.until_end().await;
    assert!(
        events
            .iter()
            .any(|event| matches!(event, ThreadEvent::ToolCallUpdate(update)
        if update.id == tool.id && update.status == Some(ToolStatus::Declined)
        && update.raw_output.as_deref() == Some("\"child tool denied\"")))
    );
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn engine_shutdown_stops_an_idle_group() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        json!({ "lock": "leader.lock" }),
        json!({ "spawn_descendant": { "path": "descendant.lock", "ignore_term": true } }),
        success(),
    ])
    .await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    let locks = ["leader.lock", "descendant.lock"]
        .map(|name| std::fs::File::open(replay.directory.path().join(name)).unwrap());
    assert!(locks.iter().all(|lock| lock.try_lock().is_err()));
    replay.engine.shutdown();
    for lock in locks {
        wait_for(|| lock.try_lock().is_ok()).await;
    }
    assert!(
        tokio::time::timeout(PATIENCE, recv_without_summary(&mut replay.events))
            .await
            .unwrap()
            .is_none()
    );
}

async fn start_then_exit() -> (Replay, String) {
    use rustix::io::Errno;
    use rustix::process::{Pid, test_kill_process};

    let mut replay = Replay::start(&[
        write("pid", "{{pid}}"),
        message(PROMPT),
        started("prompt"),
        emit("follow-up.ndjson"),
        json!({ "wait_file": "exit" }),
        json!({ "exit": 23 }),
    ])
    .await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    // The recording has no init. The id must come from the launch arguments.
    let id = saved_id(replay.directory.path());
    let pid = std::fs::read_to_string(replay.directory.path().join("pid")).unwrap();
    let pid = Pid::from_raw(pid.parse().unwrap()).unwrap();
    std::fs::write(replay.directory.path().join("exit"), []).unwrap();
    wait_for(|| test_kill_process(pid) == Err(Errno::SRCH)).await;
    (replay, id)
}

#[tokio::test]
async fn a_process_that_dies_between_turns_resumes_its_preassigned_id() {
    let (mut replay, id) = start_then_exit().await;
    write_plan(
        replay.directory.path(),
        &[
            message("Resume."),
            started("prompt"),
            emit("follow-up.ndjson"),
        ],
        Some(&id),
    );
    replay.prompt("Resume.");
    let events = replay.until_end().await;
    assert_eq!(text(&events), "Same harness session.");
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn a_missing_resume_starts_fresh_once_and_records_the_reset() {
    let (mut replay, old_id) = start_then_exit().await;
    let fresh = plan_with_handshake(
        &[
            message("Start fresh."),
            started("prompt"),
            emit("follow-up.ndjson"),
        ],
        None,
    );
    let rejected = plan(
        &args(Some(&old_id)),
        &[
            json!({ "replace_plan": fresh }),
            json!({ "stderr": format!("No conversation found with session ID: {old_id}\n") }),
            json!({ "exit": 1 }),
        ],
    );
    std::fs::write(
        replay.directory.path().join("replay.json"),
        rejected.to_string(),
    )
    .unwrap();
    replay.prompt("Start fresh.");
    let events = replay.until_end().await;
    assert!(matches!(
        events.get(1),
        Some(ThreadEvent::HarnessSessionReset)
    ));
    assert_eq!(text(&events), "Same harness session.");
    assert_eq!(end(&events, StopReason::Completed), None);
    assert_ne!(saved_id(replay.directory.path()), old_id);
}

#[tokio::test]
async fn a_startup_exit_with_a_different_error_does_not_clear_the_session_id() {
    let (mut replay, id) = start_then_exit().await;
    let rejected = plan(
        &args(Some(&id)),
        &[
            json!({ "stderr": "Could not read configuration\n" }),
            json!({ "exit": 1 }),
        ],
    );
    std::fs::write(
        replay.directory.path().join("replay.json"),
        rejected.to_string(),
    )
    .unwrap();
    replay.prompt("Resume.");
    let events = replay.until_end().await;
    assert!(end(&events, StopReason::Failed).unwrap().contains("exited"));
    assert!(!events.contains(&ThreadEvent::HarnessSessionReset));

    write_plan(
        replay.directory.path(),
        &[message("Retry."), started("prompt"), success()],
        Some(&id),
    );
    replay.prompt("Retry.");
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn claude_requires_a_working_folder_when_starting_a_thread() {
    let (engine, mut events) = start(EngineConfig::default().claude(ClaudeConfig::new(env!(
        "CARGO_BIN_EXE_avcode-replay-harness"
    ))))
    .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("not-a-folder");
    std::fs::write(&file, []).unwrap();
    for folder in [
        None,
        Some("relative".into()),
        Some(file.to_str().unwrap().into()),
        Some(directory.path().join("absent").to_str().unwrap().into()),
    ] {
        let expected = if folder.is_none() {
            avcode_events::RejectionKind::WorkingFolderRequired
        } else {
            avcode_events::RejectionKind::WorkingFolderUnusable
        };
        let _ = engine.send(Command::StartThread {
            choice: Default::default(),
            initial_prompt: None,
            request: RequestId(1),
            driver: DriverSpec::Claude,
            parent: None,
            working_directory: folder,
            permission_mode: PermissionMode::default(),
        });
        assert!(matches!(
            next(&mut events).await,
            EngineEvent::CommandRejected { kind, .. } if kind == expected
        ));
    }
}

#[tokio::test]
async fn initialize_rejection_ends_the_turn_before_sending_a_prompt() {
    let mut replay = Replay::start(&[]).await;
    let reject = plan(
        &args(None),
        &[
            json!({ "expect": {
            "type": "control_request", "request_id": "avcode-initialize",
            "request": { "subtype": "initialize", "hooks": null },
        } }),
            frame(&json!({
                "type": "control_response", "response": { "request_id": "avcode-initialize",
                    "subtype": "error", "error": "Test rejected initialize" },
            })),
            json!("hang"),
        ],
    );
    std::fs::write(
        replay.directory.path().join("replay.json"),
        reject.to_string(),
    )
    .unwrap();
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(
        end(&events, StopReason::Failed)
            .unwrap()
            .contains("rejected initialization")
    );
    assert!(!replay.directory.path().join("session.id").exists());
}

#[tokio::test]
async fn a_missing_resume_after_possible_delivery_does_not_resend() {
    let (mut replay, old_id) = start_then_exit().await;
    let fresh = plan_with_handshake(
        &[message("Start fresh."), started("prompt"), success()],
        None,
    );
    let rejected = plan_with_handshake(
        &[
            message("Start fresh."),
            json!({ "replace_plan": fresh }),
            json!({ "stderr": format!("No conversation found with session ID: {old_id}\n") }),
            json!({ "exit": 1 }),
        ],
        Some(&old_id),
    );
    std::fs::write(
        replay.directory.path().join("replay.json"),
        rejected.to_string(),
    )
    .unwrap();
    replay.prompt("Start fresh.");
    let events = replay.until_end().await;
    assert!(matches!(
        events.last(),
        Some(ThreadEvent::TurnEnd {
            failure: Some(avcode_events::TurnFailure::PromptUncertain),
            ..
        })
    ));
    assert!(!events.contains(&ThreadEvent::HarnessSessionReset));
    assert_eq!(saved_id(replay.directory.path()), old_id);
}

#[tokio::test]
async fn a_resume_diagnostic_cannot_retry_a_prompt_that_already_started() {
    let (mut replay, id) = start_then_exit().await;
    write_plan(
        replay.directory.path(),
        &[
            message("Resume."),
            started("prompt"),
            json!({ "stderr": format!("No conversation found with session ID: {id}\n") }),
            json!({ "exit": 1 }),
        ],
        Some(&id),
    );
    replay.prompt("Resume.");
    let events = replay.until_end().await;
    assert!(end(&events, StopReason::Failed).unwrap().contains("exited"));
    assert!(!events.contains(&ThreadEvent::HarnessSessionReset));
}

#[tokio::test]
async fn an_interrupt_that_left_a_prompt_queued_cannot_reuse_the_process() {
    let (before, _) = split_session("interrupted.ndjson", "control_response", false);
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        before,
        interrupt(),
        frame(&json!({ "type": "result", "subtype": "error_interrupted" })),
        frame(&json!({
            "type": "control_response",
            "response": { "request_id": "avcode-interrupt-{{prompt}}", "subtype": "success",
                "response": { "still_queued": ["{{prompt}}"] } },
        })),
        json!("hang"),
    ])
    .await;
    replay.prompt(PROMPT);
    assert!(matches!(
        replay.event().await,
        ThreadEvent::UserMessage { .. }
    ));
    assert!(matches!(
        replay.event().await,
        ThreadEvent::MessageChunk { .. }
    ));
    let id = saved_id(replay.directory.path());
    write_plan(
        replay.directory.path(),
        &[message("Next."), started("prompt"), success()],
        Some(&id),
    );
    replay.cancel();
    end(&replay.until_end().await, StopReason::Cancelled);
    replay.prompt("Next.");
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn an_exit_with_partial_stdout_still_reports_that_claude_is_signed_out() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        json!({"stdout":"{\"type\":"}),
        json!({"stderr":"Not logged in · Please run /login\n"}),
        json!({"exit":1}),
    ])
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    let detail = end(&events, StopReason::Failed).unwrap();
    assert!(detail.to_lowercase().contains("sign in"), "{detail}");
}

#[tokio::test]
async fn an_unknown_result_can_report_a_successful_end_turn() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        emit("result-future-success.ndjson"),
    ])
    .await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn a_resume_replacement_is_recorded_and_used_at_the_next_process_launch() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("threads.sqlite");
    write_plan(
        dir.path(),
        &[message(PROMPT), started("prompt"), emit("read.ndjson")],
        None,
    );
    let (engine, mut events) = open_saved_claude(&database);
    engine
        .send(Command::StartThread {
            choice: Default::default(),
            request: RequestId(1),
            driver: DriverSpec::Claude,
            working_directory: dir.path().to_str().map(str::to_owned),
            parent: None,
            permission_mode: PermissionMode::Ask,
            initial_prompt: None,
        })
        .unwrap();
    let EngineEvent::ThreadStarted { thread, .. } = next(&mut events).await else {
        panic!("expected the thread to start");
    };
    let send = |engine: &Engine, text: &str| {
        engine
            .send(Command::SendPrompt {
                request: None,
                thread: thread.id.clone(),
                text: text.into(),
            })
            .unwrap();
    };
    send(&engine, PROMPT);
    assert_eq!(finish_saved(&mut events).await, 0);
    let session = saved_id(dir.path());
    drop(engine);

    write_plan(
        dir.path(),
        &[
            message("Resume."),
            started("prompt"),
            emit("resume-replaced.ndjson"),
        ],
        Some(&session),
    );
    let (engine, mut events) = open_saved_claude(&database);
    send(&engine, "Resume.");
    assert_eq!(finish_saved(&mut events).await, 1);
    drop(engine);

    write_plan(
        dir.path(),
        &[
            message("Resume again."),
            started("prompt"),
            emit("read.ndjson"),
        ],
        Some("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"),
    );
    let (engine, mut events) = open_saved_claude(&database);
    send(&engine, "Resume again.");
    assert_eq!(finish_saved(&mut events).await, 0);
}

async fn finish_saved(events: &mut EngineEvents) -> usize {
    let entries =
        claude_entries_through(events, |event| matches!(event, ThreadEvent::TurnEnd { .. })).await;
    let events: Vec<_> = entries.into_iter().map(|entry| entry.event).collect();
    assert_eq!(end(&events, StopReason::Completed), None);
    events
        .iter()
        .filter(|event| **event == ThreadEvent::HarnessSessionReset)
        .count()
}

#[tokio::test]
async fn startup_noise_is_bounded_across_many_complete_frames() {
    let noise = format!("{}\n", "x".repeat(512 * 1024));
    let mut replay = Replay::start(&[]).await;
    let raw = plan(
        &args(None),
        &[json!({"repeat":{"text":noise,"count":65}}), json!("hang")],
    );
    std::fs::write(replay.directory.path().join("replay.json"), raw.to_string()).unwrap();
    replay.prompt(PROMPT);
    assert_eq!(
        end(&replay.until_end().await, StopReason::Failed),
        Some("Claude Code exceeded the 32 MiB stdout budget during setup")
    );
}

#[tokio::test]
async fn a_resumed_native_task_uses_its_original_timeline_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("threads.sqlite");
    write_plan(
        dir.path(),
        &[
            message(PROMPT),
            started("prompt"),
            frame(
                &json!({"type":"assistant","message":{"id":"agent-launch","content":[
                    {"type":"tool_use","id":"original-agent-tool","name":"Agent","input":{"description":"Review"}}
                ]}}),
            ),
            frame(
                &json!({"type":"system","subtype":"task_started","session_id":"{{session}}",
                    "task_id":"stable-agent-task","tool_use_id":"original-agent-tool","task_type":"local_agent"
                }),
            ),
            success(),
        ],
        None,
    );
    let (engine, mut events) = open_saved_claude(&database);
    engine
        .send(Command::StartThread {
            choice: Default::default(),
            request: RequestId(1),
            driver: DriverSpec::Claude,
            working_directory: dir.path().to_str().map(str::to_owned),
            parent: None,
            permission_mode: PermissionMode::Ask,
            initial_prompt: None,
        })
        .unwrap();
    let EngineEvent::ThreadStarted { thread, .. } = next(&mut events).await else {
        panic!("expected the thread to start");
    };
    engine
        .send(Command::SendPrompt {
            thread: thread.id.clone(),
            text: PROMPT.into(),
            request: None,
        })
        .unwrap();
    assert_eq!(finish_saved(&mut events).await, 0);
    let id = saved_id(dir.path());
    drop(engine);

    write_plan(
        dir.path(),
        &[
            message("Resume the subagent."),
            started("prompt"),
            frame(
                &json!({"type":"system","subtype":"task_started","session_id":id,
                    "task_id":"stable-agent-task","tool_use_id":"new-agent-tool","task_type":"local_agent"
                }),
            ),
            frame(
                &json!({"type":"assistant","parent_tool_use_id":"new-agent-tool","agent_id":"stable-agent-task",
                    "message":{"id":"agent-answer","content":[{"type":"text","text":"Resumed activity."}]}
                }),
            ),
            success(),
        ],
        Some(&id),
    );
    let (engine, mut events) = open_saved_claude(&database);
    engine
        .send(Command::SendPrompt {
            thread: thread.id,
            text: "Resume the subagent.".into(),
            request: None,
        })
        .unwrap();
    let log = claude_entries_through(&mut events, |event| {
        matches!(event, ThreadEvent::TurnEnd { .. })
    })
    .await;
    assert!(log.iter().any(|entry| matches!(&entry.event,
        ThreadEvent::NativeSubagentEntry { id, item: avcode_events::NativeSubagentItem::MessageChunk { text }, .. }
        if id == "original-agent-tool" && text == "Resumed activity."
    )));
}
