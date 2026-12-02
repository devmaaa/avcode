//! The public engine handle driving a process that only plays local files.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use avcode_engine::{ClaudeConfig, Engine, EngineConfig, EngineEvents, start};
use avcode_events::{
    Command, DriverSpec, EngineEvent, PermissionMode, PermissionModeCause, PermissionOptionKind,
    PermissionOutcome, PermissionResolver, RequestId, Seq, StopReason, ThreadEvent, ThreadId,
    ThreadLogEntry, ToolStatus,
};
use serde_json::{Value, json};
use tempfile::TempDir;

#[path = "claude/choice.rs"]
mod choice;
#[path = "claude/gaps.rs"]
mod gaps;
#[path = "claude/native.rs"]
mod native;

const PROMPT: &str = "Read the greeting.\nKeep it brief.";
#[path = "backpressure_support/mod.rs"]
mod backpressure_support;

#[path = "claude/backpressure.rs"]
mod backpressure;
const PATIENCE: Duration = Duration::from_secs(5);

struct Replay {
    engine: Engine,
    events: EngineEvents,
    thread: ThreadId,
    seq: Seq,
    directory: TempDir,
}

impl Replay {
    async fn start(steps: &[Value]) -> Self {
        Self::start_with_mode(steps, PermissionMode::Ask, "default").await
    }

    async fn start_with_mode(steps: &[Value], mode: PermissionMode, argument: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let plan = plan_with_mode(steps, None, argument);
        std::fs::write(directory.path().join("replay.json"), plan.to_string()).unwrap();

        let config = ClaudeConfig::new(env!("CARGO_BIN_EXE_avcode-replay-harness"));
        let (engine, mut events) = start(
            EngineConfig::default()
                .claude(config)
                .cancel_grace(Duration::from_secs(3)),
        )
        .unwrap();
        let _ = engine.send(Command::StartThread {
            choice: Default::default(),
            initial_prompt: None,
            request: RequestId(1),
            driver: DriverSpec::Claude,
            parent: None,
            working_directory: Some(directory.path().to_str().unwrap().into()),
            permission_mode: mode,
        });
        let EngineEvent::ThreadStarted {
            thread,
            request: Some(RequestId(1)),
        } = next(&mut events).await
        else {
            panic!("expected the Claude thread to start");
        };
        let mut replay = Self {
            engine,
            events,
            thread: thread.id,
            seq: Seq::FIRST,
            directory,
        };
        assert_eq!(
            replay.event().await,
            ThreadEvent::PermissionModeChanged {
                requested: mode,
                effective: mode,
                cause: PermissionModeCause::Person,
            }
        );
        replay
    }

    fn prompt(&self, text: &str) {
        let _ = self.engine.send(Command::SendPrompt {
            request: None,
            thread: self.thread.clone(),
            text: text.into(),
        });
    }

    fn cancel(&self) {
        let _ = self.engine.send(Command::CancelTurn {
            request: None,
            thread: self.thread.clone(),
        });
    }

    async fn event(&mut self) -> ThreadEvent {
        loop {
            let event = next(&mut self.events).await;
            // A command's receipt can arrive between entries.
            if matches!(event, EngineEvent::CommandCompleted { .. }) {
                continue;
            }
            let EngineEvent::Thread { thread, entry } = event else {
                panic!("expected a thread event, got {event:?}");
            };
            assert_eq!(thread, self.thread);
            assert_eq!(entry.seq, self.seq);
            self.seq = self.seq.next();
            if !matches!(
                entry.event,
                ThreadEvent::TurnContext { .. } | ThreadEvent::MessageItem { .. }
            ) {
                return entry.event;
            }
        }
    }

    async fn until_end(&mut self) -> Vec<ThreadEvent> {
        let mut events = Vec::new();
        loop {
            let event = self.event().await;
            let ended = matches!(&event, ThreadEvent::TurnEnd { .. });
            events.push(event);
            if ended {
                return events;
            }
        }
    }
}

fn args(resume: Option<&str>) -> Vec<String> {
    args_for_mode(resume, "default")
}

fn args_for_mode(resume: Option<&str>, argument: &str) -> Vec<String> {
    let mut args: Vec<_> = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--include-partial-messages",
        "--verbose",
        "--permission-prompt-tool",
        "stdio",
        "--replay-user-messages",
        "--permission-mode",
        argument,
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    if let Some(id) = resume {
        args.push(format!("--resume={id}"));
    } else {
        args.extend(["--session-id".into(), "{{session}}".into()]);
    }
    args
}

fn plan(args: &[String], steps: &[Value]) -> Value {
    json!({
        "args": args,
        "env": [["CLAUDE_CODE_ENTRYPOINT", "avcode"]],
        "steps": steps,
    })
}

fn plan_with_handshake(steps: &[Value], resume: Option<&str>) -> Value {
    plan_with_mode(steps, resume, "default")
}

fn plan_with_mode(steps: &[Value], resume: Option<&str>, argument: &str) -> Value {
    let mut chain = vec![
        json!({ "expect": {
            "type": "control_request", "request_id": "avcode-initialize",
            "request": { "subtype": "initialize", "hooks": null },
        } }),
        modes::initialization_report(argument),
    ];
    if resume.is_none() {
        chain.push(write("session.id", "{{session}}"));
    }
    chain.extend_from_slice(steps);
    plan(&args_for_mode(resume, argument), &chain)
}

fn write_plan(directory: &Path, steps: &[Value], resume: Option<&str>) {
    std::fs::write(
        directory.join("replay.json"),
        plan_with_handshake(steps, resume).to_string(),
    )
    .unwrap();
}

fn frame(value: &Value) -> Value {
    json!({ "stdout": format!("{value}\n") })
}

fn write(path: &str, text: &str) -> Value {
    json!({ "write": { "path": path, "text": text } })
}

fn saved_id(directory: &Path) -> String {
    let id = std::fs::read_to_string(directory.join("session.id")).unwrap();
    assert_eq!(
        id.split('-').map(str::len).collect::<Vec<_>>(),
        [8, 4, 4, 4, 12]
    );
    assert_eq!(id.chars().nth(14), Some('4'));
    assert!(id.chars().all(|c| c == '-' || c.is_ascii_hexdigit()));
    id
}

async fn next(events: &mut EngineEvents) -> EngineEvent {
    tokio::time::timeout(PATIENCE, recv_without_summary(events))
        .await
        .expect("an engine event in time")
        .expect("engine still running")
}

async fn recv_without_summary(events: &mut EngineEvents) -> Option<EngineEvent> {
    loop {
        let event = events.recv().await;
        if !matches!(event, Some(EngineEvent::ThreadSummaryChanged { .. })) {
            return event;
        }
    }
}

fn session_path(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../engine/tests/recorded-sessions/claude")
        .join(file)
}

fn emit(file: &str) -> Value {
    json!({ "emit": session_path(file) })
}

fn message(text: &str) -> Value {
    offer(text, "prompt")
}

fn offer(text: &str, id: &str) -> Value {
    json!({ "expect": {
        "type": "user", "parent_tool_use_id": null, "uuid": format!("{{{{{id}}}}}"),
        "message": { "role": "user", "content": text },
    } })
}

fn started(id: &str) -> Value {
    frame(&json!({
        "type": "command_lifecycle", "state": "started", "command_uuid": format!("{{{{{id}}}}}"),
    }))
}

fn interrupt() -> Value {
    json!({ "expect": {
        "type": "control_request", "request_id": "avcode-interrupt-{{prompt}}",
        "request": { "subtype": "interrupt" },
    } })
}

fn split_session(file: &str, boundary: &str, boundary_in_prefix: bool) -> (Value, Value) {
    let recording = std::fs::read_to_string(session_path(file)).unwrap();
    let lines: Vec<_> = recording
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    let index = lines
        .iter()
        .position(|line| line.contains(boundary))
        .unwrap()
        + usize::from(boundary_in_prefix);
    (
        json!({ "stdout": format!("{}\n", lines[..index].join("\n")) }),
        json!({ "stdout": format!("{}\n", lines[index..].join("\n")) }),
    )
}

fn text(events: &[ThreadEvent]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            ThreadEvent::MessageChunk { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn end(events: &[ThreadEvent], expected: StopReason) -> Option<&str> {
    let Some(ThreadEvent::TurnEnd { reason, detail, .. }) = events.last() else {
        panic!("expected turn end, got {events:?}");
    };
    assert_eq!(*reason, expected, "{detail:?}");
    detail.as_deref()
}

#[tokio::test]
async fn full_turn_and_follow_up_share_the_same_process() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        emit("read.ndjson"),
        offer("Keep going.", "second"),
        started("second"),
        emit("follow-up.ndjson"),
    ])
    .await;
    replay.prompt(PROMPT);
    let first = replay.until_end().await;
    assert!(matches!(&first[0], ThreadEvent::UserMessage { text } if text == PROMPT));
    assert_eq!(text(&first), "The file contains a short greeting.");
    assert_eq!(end(&first, StopReason::Completed), None);
    assert!(
        first
            .iter()
            .any(|event| matches!(event, ThreadEvent::ToolCallUpdate(update)
        if update.status == Some(ToolStatus::Completed)))
    );
    assert!(
        first
            .iter()
            .any(|event| matches!(event, ThreadEvent::Usage(usage)
        if usage.input_tokens == Some(4) && usage.output_tokens == Some(144)))
    );

    replay.prompt("Keep going.");
    let second = replay.until_end().await;
    assert_eq!(text(&second), "Same harness session.");
    assert_eq!(end(&second, StopReason::Completed), None);
}

#[tokio::test]
async fn drift_and_garbage_do_not_prevent_completion() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        emit("protocol-drift.ndjson"),
    ])
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(text(&events), "Still here.");
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn permission_round_trip_allows_the_tool() {
    permission(true).await;
}

#[tokio::test]
async fn permission_round_trip_rejects_the_tool() {
    permission(false).await;
}

async fn permission(allow: bool) {
    let (file, boundary, answer, status, expected_text) = if allow {
        (
            "permission-allow.ndjson",
            "Waiting for permission.",
            json!({
                "behavior": "allow", "updatedInput": { "command": "printf done" },
            }),
            ToolStatus::Completed,
            "The command ran.",
        )
    } else {
        (
            "permission-reject.ndjson",
            "can_use_tool",
            json!({
                "behavior": "deny", "message": "Permission was rejected in avcode.",
            }),
            ToolStatus::Declined,
            "The command was rejected.",
        )
    };
    let (before, after) = split_session(file, boundary, true);
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        before,
        json!({
            "expect": { "type": "control_response", "response": {
                "subtype": "success", "request_id": "request-permission", "response": answer,
            } },
        }),
        after,
    ])
    .await;
    replay.prompt(PROMPT);
    let (call, id, options) = expect_permission(&mut replay).await;
    if allow {
        assert_eq!(
            replay.event().await,
            ThreadEvent::MessageChunk {
                text: "Waiting for permission. ".into()
            }
        );
    }
    let choice = if allow {
        PermissionOptionKind::AllowOnce
    } else {
        PermissionOptionKind::RejectOnce
    };
    let option = options
        .into_iter()
        .find(|option| option.kind == choice)
        .unwrap()
        .id;
    let outcome = PermissionOutcome::Selected { option };
    let _ = replay
        .engine
        .answer_fixture_permission(Command::AnswerPermission {
            reviewed_through: None,
            request: None,
            thread: replay.thread.clone(),
            id: id.clone(),
            outcome: outcome.clone(),
        });
    let events = replay.until_end().await;
    assert_eq!(
        events[0],
        ThreadEvent::PermissionResolved {
            id,
            outcome,
            by: PermissionResolver::Person,
        }
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, ThreadEvent::ToolCallUpdate(update)
        if update.id == call.id && update.status == Some(status)))
    );
    assert_eq!(text(&events), expected_text);
    assert_eq!(end(&events, StopReason::Completed), None);
}

async fn expect_permission(
    replay: &mut Replay,
) -> (
    avcode_events::ToolCall,
    avcode_events::PermissionId,
    Vec<avcode_events::PermissionOption>,
) {
    assert!(matches!(
        replay.event().await,
        ThreadEvent::UserMessage { .. }
    ));
    let ThreadEvent::ToolCall(call) = replay.event().await else {
        panic!("expected a tool call before its permission request");
    };
    let ThreadEvent::PermissionRequest {
        id,
        tool_call,
        options,
        target,
        ..
    } = replay.event().await
    else {
        panic!("expected a permission request");
    };
    assert_eq!(call.id, tool_call);
    if call.id.0 == "tool-print" {
        use avcode_events::{PermissionDescription, PermissionTarget};
        assert!(matches!(target, Some(PermissionTarget::Review {
            description: PermissionDescription::Described { tool },
            target: Some(target), ..
        }) if tool == "Bash" &&
            matches!(target.as_ref(), PermissionTarget::CommandLine { command } if command == "printf done")));
    }
    (call, id, options)
}

#[tokio::test]
async fn cancellation_sends_an_interrupt_before_ending_the_turn() {
    let (before, after) = split_session("interrupted.ndjson", "control_response", false);
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        before,
        interrupt(),
        after,
    ])
    .await;
    replay.prompt(PROMPT);
    assert!(matches!(
        replay.event().await,
        ThreadEvent::UserMessage { .. }
    ));
    assert_eq!(
        replay.event().await,
        ThreadEvent::MessageChunk {
            text: "Before interruption.".into()
        }
    );
    // The replay sends a usage event only after checking the exact interrupt.
    replay.cancel();
    let events = replay.until_end().await;
    assert!(
        events.iter().any(
            |event| matches!(event, ThreadEvent::Usage(usage) if usage.output_tokens == Some(1))
        )
    );
    assert_eq!(end(&events, StopReason::Cancelled), None);
}

#[tokio::test]
async fn cancellation_kills_a_descendant_when_the_harness_ignores_interrupt() {
    let (before, _) = split_session("interrupted.ndjson", "control_response", false);
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        json!({ "spawn_descendant": { "path": "descendant.lock", "ignore_term": true } }),
        before,
        interrupt(),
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
    let lock = std::fs::File::open(replay.directory.path().join("descendant.lock")).unwrap();
    assert!(lock.try_lock().is_err());

    replay.cancel();
    end(&replay.until_end().await, StopReason::Cancelled);
    wait_for(|| lock.try_lock().is_ok()).await;
}

async fn wait_for(mut condition: impl FnMut() -> bool) {
    tokio::time::timeout(PATIENCE, async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the replay reached its synchronization point");
}

#[tokio::test]
async fn crashed_harness_reports_one_safe_line_and_thread_stays_alive() {
    let (before, _) = split_session("read.ndjson", r#""begun_message_ids""#, false);
    let mut replay = Replay::start(&[
        message(PROMPT), started("prompt"), before, json!({ "stderr": format!("discard this prefix {}\nharness crashed\n", "x".repeat(16_000)) }),
        json!({ "exit": 23 }),
    ]).await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(text(&events), "The file contains a short greeting.");
    let detail = end(&events, StopReason::Failed).unwrap();
    assert!(detail.contains("before its turn result"));
    assert!(detail.contains("23"));
    assert_eq!(detail.lines().count(), 1);
    assert!(!detail.contains("harness crashed"));
    assert!(!detail.contains("discard this prefix"));
    let _ = replay.engine.send(Command::ReplayThread {
        page: None,
        request: None,
        thread: replay.thread.clone(),
        after: None,
    });
    assert!(
        matches!(next(&mut replay.events).await, EngineEvent::ThreadReplay { entries, .. } if entries.len() as u64 == replay.seq.0 - Seq::FIRST.0)
    );
    write_plan(
        replay.directory.path(),
        &[
            message("After crash."),
            started("prompt"),
            emit("follow-up.ndjson"),
        ],
        Some(&saved_id(replay.directory.path())),
    );
    replay.prompt("After crash.");
    let resumed = replay.until_end().await;
    assert_eq!(text(&resumed), "Same harness session.");
    assert_eq!(end(&resumed, StopReason::Completed), None);
}

#[tokio::test]
async fn oversized_unterminated_line_is_bounded() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        json!({ "repeat": { "text": "a".repeat(8192), "count": 129 } }),
        json!("hang"),
    ])
    .await;
    replay.prompt(PROMPT);
    assert!(
        end(&replay.until_end().await, StopReason::Failed)
            .unwrap()
            .contains("line exceeded 1 MiB")
    );
}

#[tokio::test]
async fn a_turn_can_receive_sixty_four_mib_of_stdout() {
    let mut replay = Replay::start(&[
        message(PROMPT), started("prompt"),
        json!({ "repeat": { "text": format!("{{\"type\":\"keep_alive\",\"pad\":\"{}\"}}\n", "x".repeat(65_536)), "count": 1024 } }),
        emit("follow-up.ndjson"),
    ]).await;
    replay.prompt(PROMPT);
    // This burst yields no thread events while the harness is writing.
    let ending = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let EngineEvent::Thread { entry, .. } = replay.events.recv().await.unwrap()
                && matches!(entry.event, ThreadEvent::TurnEnd { .. })
            {
                break entry.event;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(end(&[ending], StopReason::Completed), None);
}

#[tokio::test]
async fn restart_resumes_the_saved_claude_harness_session() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("threads.sqlite");
    let (prefix, _) = split_session("read.ndjson", r#""type":"text_delta""#, true);
    write_plan(
        directory.path(),
        &[
            message(PROMPT),
            started("prompt"),
            prefix,
            message("Wait for input until avcode closes."),
        ],
        None,
    );
    let (engine, mut events) = open_saved_claude(&database);
    let _ = engine.send(Command::StartThread {
        choice: Default::default(),
        initial_prompt: None,
        request: RequestId(1),
        driver: DriverSpec::Claude,
        parent: None,
        working_directory: Some(directory.path().to_str().unwrap().into()),
        permission_mode: PermissionMode::default(),
    });
    let EngineEvent::ThreadStarted { thread, .. } = next(&mut events).await else {
        panic!("expected the Claude thread to start");
    };
    let _ = engine.send(Command::SendPrompt {
        request: None,
        thread: thread.id.clone(),
        text: PROMPT.into(),
    });
    let first = claude_entries_through(&mut events, |event| {
        matches!(event, ThreadEvent::MessageChunk { .. })
    })
    .await;
    drop(engine);

    // The replay plan is in the saved folder and checks the saved session id.
    write_plan(
        directory.path(),
        &[
            message("Keep going."),
            started("prompt"),
            emit("follow-up.ndjson"),
        ],
        Some(&saved_id(directory.path())),
    );
    let (engine, mut events) = open_saved_claude(&database);
    let _ = engine.send(Command::ListThreads {
        include_archived: false,
        request: RequestId(2),
    });
    let EngineEvent::ThreadList { threads, .. } = next(&mut events).await else {
        panic!("expected the Claude thread to be listed");
    };
    assert_eq!(threads[0].info, thread);
    assert_eq!(
        threads[0].activity,
        avcode_events::ThreadActivity::Interrupted
    );
    assert_eq!(
        threads[0].working_directory.as_deref(),
        directory.path().to_str()
    );

    let _ = engine.send(Command::ReplayThread {
        page: None,
        request: None,
        thread: thread.id.clone(),
        after: None,
    });
    let EngineEvent::ThreadReplay { entries, .. } = next(&mut events).await else {
        panic!("expected the saved Claude log");
    };
    assert_eq!(&entries[..first.len()], first);
    assert!(matches!(
        entries.last().unwrap().event,
        ThreadEvent::TurnEnd {
            reason: StopReason::Interrupted,
            ref detail, ..
        } if detail.as_deref() == Some("The previous turn was interrupted before it could finish.")
    ));

    let _ = engine.send(Command::SendPrompt {
        request: None,
        thread: thread.id,
        text: "Keep going.".into(),
    });
    let resumed = claude_entries_through(&mut events, |event| {
        matches!(event, ThreadEvent::TurnEnd { .. })
    })
    .await;
    assert_eq!(resumed[0].seq, entries.last().unwrap().seq.next());
    let resumed_events: Vec<_> = resumed.iter().map(|entry| entry.event.clone()).collect();
    assert_eq!(end(&resumed_events, StopReason::Completed), None);
    assert!(resumed.iter().any(|entry| matches!(&entry.event,
        ThreadEvent::MessageChunk { text } if text == "Same harness session.")));
}

fn open_saved_claude(database: &Path) -> (Engine, EngineEvents) {
    start(
        EngineConfig::default()
            .database_path(database)
            .claude(ClaudeConfig::new(env!(
                "CARGO_BIN_EXE_avcode-replay-harness"
            ))),
    )
    .unwrap()
}

async fn claude_entries_through(
    events: &mut EngineEvents,
    done: impl Fn(&ThreadEvent) -> bool,
) -> Vec<ThreadLogEntry> {
    let mut entries = Vec::new();
    loop {
        let event = next(events).await;
        let EngineEvent::Thread { entry, .. } = event else {
            panic!("expected a Claude thread entry, got {event:?}");
        };
        let ended = done(&entry.event);
        entries.push(entry);
        if ended {
            return entries;
        }
    }
}

#[path = "claude/edge.rs"]
mod edge;
#[path = "claude/lifecycle.rs"]
mod lifecycle;
#[path = "claude/mode_lifecycle.rs"]
mod mode_lifecycle;
#[path = "claude/modes.rs"]
mod modes;
#[path = "claude/questions.rs"]
mod questions;
