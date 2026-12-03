//! Exercises the Codex driver through the public engine handle and local replay.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "codex/approval_input.rs"]
mod approval_input;
#[path = "codex/choice.rs"]
mod choice;
#[path = "codex/discovery.rs"]
mod discovery;
#[path = "codex/edge_cases.rs"]
mod edge_cases;
#[path = "codex/lifecycle.rs"]
mod lifecycle;
#[path = "codex/mcp_approvals.rs"]
mod mcp_approvals;
#[path = "codex/native.rs"]
mod native;
#[path = "codex/questions.rs"]
mod questions;
#[path = "codex/review.rs"]
mod review;

use std::path::{Path, PathBuf};
use std::time::Duration;

use avcode_engine::{CodexConfig, Engine, EngineConfig, EngineEvents, start};
use avcode_events::{
    Command, DriverSpec, EngineEvent, PermissionMode, PermissionOptionKind, PermissionOutcome,
    PermissionResolver, RequestId, Seq, StopReason, ThreadEvent, ThreadId, ToolStatus,
};
use serde_json::{Value, json};
use tempfile::TempDir;

const PROMPT: &str = "Read the greeting.\nKeep it brief.";
#[path = "backpressure_support/mod.rs"]
mod backpressure_support;

#[path = "codex/backpressure.rs"]
mod backpressure;
const PATIENCE: Duration = Duration::from_secs(8);
const SESSION: &str = "codex-thread";

struct Replay {
    engine: Engine,
    events: EngineEvents,
    thread: ThreadId,
    seq: Seq,
    directory: TempDir,
    catalogues: Vec<avcode_events::HarnessCatalogue>,
}

impl Replay {
    async fn start(steps: &[Value]) -> Self {
        Self::with_mode(
            "workspace-write",
            "untrusted",
            "user",
            PermissionMode::Ask,
            steps,
        )
        .await
    }

    async fn with_mode(
        sandbox: &str,
        approvals: &str,
        reviewer: &str,
        mode: PermissionMode,
        steps: &[Value],
    ) -> Self {
        let mut all = handshake();
        all.extend(open(sandbox, approvals, reviewer, None));
        all.extend_from_slice(steps);
        Self::with_plan(mode, &all).await
    }

    async fn with_plan(mode: PermissionMode, all: &[Value]) -> Self {
        let directory = tempfile::tempdir().unwrap();
        write_plan(directory.path(), all);
        let (engine, mut events) = open_engine(directory.path());
        let thread = start_thread(&engine, &mut events, directory.path(), mode).await;
        Self {
            engine,
            events,
            thread,
            seq: Seq::FIRST,
            directory,
            catalogues: Vec::new(),
        }
    }

    fn prompt(&self, text: &str) {
        send_prompt(&self.engine, &self.thread, text);
    }

    fn cancel(&self) {
        let _ = self.engine.send(Command::CancelTurn {
            request: None,
            thread: self.thread.clone(),
        });
    }

    async fn event(&mut self) -> ThreadEvent {
        loop {
            let (thread, entry) = loop {
                match next(&mut self.events).await {
                    EngineEvent::Thread { thread, entry } => break (thread, entry),
                    EngineEvent::HarnessCatalogueChanged { catalogue } => {
                        self.catalogues.push(catalogue);
                    }
                    EngineEvent::CommandCompleted { .. } => {}
                    other => panic!("expected a Codex thread event, got {other:?}"),
                }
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
            let ended = matches!(event, ThreadEvent::TurnEnd { .. });
            events.push(event);
            if ended {
                return events;
            }
        }
    }
}

fn open_engine(directory: &Path) -> (Engine, EngineEvents) {
    start(
        EngineConfig::default()
            .database_path(directory.join("threads.sqlite"))
            .codex(CodexConfig::new(env!(
                "CARGO_BIN_EXE_avcode-replay-harness"
            )))
            .cancel_grace(Duration::from_secs(2)),
    )
    .unwrap()
}

async fn start_thread(
    engine: &Engine,
    events: &mut EngineEvents,
    folder: &Path,
    mode: PermissionMode,
) -> ThreadId {
    let _ = engine.send(Command::StartThread {
        choice: Default::default(),
        initial_prompt: None,
        request: RequestId(1),
        driver: DriverSpec::Codex,
        parent: None,
        working_directory: Some(folder.to_str().unwrap().to_owned()),
        permission_mode: mode,
    });
    let EngineEvent::ThreadStarted {
        thread,
        request: Some(RequestId(1)),
    } = next(events).await
    else {
        panic!("expected the Codex thread to start");
    };
    thread.id
}

fn send_prompt(engine: &Engine, thread: &ThreadId, text: &str) {
    let _ = engine.send(Command::SendPrompt {
        request: None,
        thread: thread.clone(),
        text: text.into(),
    });
}

fn write_plan(directory: &Path, steps: &[Value]) {
    std::fs::write(directory.join("replay.json"), plan(steps).to_string()).unwrap();
}

fn plan(steps: &[Value]) -> Value {
    let path = std::env::var("PATH").unwrap();
    json!({ "args": ["app-server"], "env": [["PATH", path]], "steps": steps })
}

fn handshake() -> Vec<Value> {
    vec![
        expect(
            "initialize",
            1,
            json!({"clientInfo":{"name":"avcode","title":"avcode","version":env!("CARGO_PKG_VERSION")},"capabilities":{"optOutNotificationMethods":["turn/diff/updated"]}}),
        ),
        frame(&json!({"id":1,"result":{"userAgent":"avcode/0.171.0 (macOS; aarch64)"}})),
        json!({"expect":{"method":"initialized"}}),
    ]
}

fn open(sandbox: &str, approvals: &str, reviewer: &str, resume: Option<&str>) -> Vec<Value> {
    open_at(2, sandbox, approvals, reviewer, resume)
}

fn open_at(
    id: u64,
    sandbox: &str,
    approvals: &str,
    reviewer: &str,
    resume: Option<&str>,
) -> Vec<Value> {
    let mut config = json!({"features.goals":false});
    let report = match sandbox {
        "workspace-write" => {
            config["sandbox_workspace_write"] = json!({
                "writable_roots": [], "network_access": false,
                "exclude_tmpdir_env_var": true, "exclude_slash_tmp": true,
            });
            json!({
                "type":"workspaceWrite","writableRoots":[],"networkAccess":false,
                "excludeTmpdirEnvVar":true,"excludeSlashTmp":true,
            })
        }
        "read-only" => json!({"type":"readOnly","networkAccess":false}),
        "danger-full-access" => json!({"type":"dangerFullAccess"}),
        _ => panic!("unknown test sandbox {sandbox}"),
    };
    let mut params = json!({
        "cwd":"{{cwd}}",
        "sandbox":sandbox,
        "approvalPolicy":approvals,
        "approvalsReviewer":reviewer,
        "config":config,
    });
    if let Some(old) = resume {
        params["threadId"] = json!(old);
        params["excludeTurns"] = json!(true);
        let reply =
            if sandbox == "workspace-write" && approvals == "untrusted" && reviewer == "user" {
                emit("resume.ndjson")
            } else {
                open_reply(id, old, approvals, reviewer, &report)
            };
        vec![expect("thread/resume", id, params), reply]
    } else {
        vec![
            expect("thread/start", id, params),
            open_reply(id, SESSION, approvals, reviewer, &report),
        ]
    }
}

fn open_reply(id: u64, session: &str, policy: &str, reviewer: &str, sandbox: &Value) -> Value {
    frame(
        &json!({"id":id,"result":{"thread":{"id":session,"turns":[]},"cwd":"{{cwd}}",
            "approvalPolicy":policy,"approvalsReviewer":reviewer,"sandbox":sandbox
        }}),
    )
}

fn expect(method: &str, id: u64, params: Value) -> Value {
    let mut step = json!({"expect":{"id":id,"method":method}});
    step["expect"]["params"] = params;
    step
}

fn turn(id: u64, text: &str) -> Value {
    turn_with(
        id,
        SESSION,
        text,
        "untrusted",
        "user",
        json!({
            "type":"workspaceWrite",
            "writableRoots":["{{cwd}}"],
            "networkAccess":false,
            "excludeTmpdirEnvVar":true,
            "excludeSlashTmp":true,
        }),
    )
}

fn turn_with(
    id: u64,
    session: &str,
    text: &str,
    policy: &str,
    reviewer: &str,
    sandbox: Value,
) -> Value {
    let mut params = json!({
        "threadId":session,"rootTurnId":format!("{{{{root-{id}}}}}"),"cwd":"{{cwd}}","input":[{"type":"text","text":text,"text_elements":[]}],
        "approvalPolicy":policy,"approvalsReviewer":reviewer,
    });
    params["sandboxPolicy"] = sandbox;
    expect("turn/start", id, params)
}

fn turn_reply(request_id: u64, turn_id: &str) -> Value {
    frame(
        &json!({"id":request_id,"result":{"turn":{"id":turn_id,"rootTurnId":format!("{{{{root-{request_id}}}}}"),"status":"inProgress"}}}),
    )
}

fn turn_end(turn_id: &str, status: &str) -> Value {
    frame(
        &json!({"method":"turn/completed","params":{"threadId":SESSION,"turn":{"id":turn_id,"status":status}}}),
    )
}

fn interrupt(id: u64) -> Value {
    expect(
        "turn/interrupt",
        id,
        json!({"threadId":SESSION,"turnId":"turn-1"}),
    )
}

fn frame(value: &Value) -> Value {
    json!({"stdout":format!("{value}\n")})
}

fn session_path(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../engine/tests/recorded-sessions/codex")
        .join(file)
}

fn emit(file: &str) -> Value {
    json!({"emit":session_path(file)})
}

fn split(file: &str, boundary: &str, after: bool) -> (Value, Value) {
    let recording = std::fs::read_to_string(session_path(file)).unwrap();
    let lines: Vec<_> = recording
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    let position = lines
        .iter()
        .position(|line| line.contains(boundary))
        .unwrap()
        + usize::from(after);
    (
        json!({"stdout":format!("{}\n",lines[..position].join("\n"))}),
        json!({"stdout":format!("{}\n",lines[position..].join("\n"))}),
    )
}

async fn next(events: &mut EngineEvents) -> EngineEvent {
    tokio::time::timeout(PATIENCE, async {
        loop {
            let event = events.recv().await;
            if !matches!(event, Some(EngineEvent::ThreadSummaryChanged { .. })) {
                break event;
            }
        }
    })
    .await
    .expect("an engine event in time")
    .expect("engine still running")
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
        panic!("expected a turn end");
    };
    assert_eq!(*reason, expected, "{detail:?}");
    detail.as_deref()
}

#[tokio::test]
async fn initializes_and_runs_two_turns_on_the_same_process() {
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        emit("answer.ndjson"),
        turn(4, "Continue."),
        emit("follow-up.ndjson"),
    ])
    .await;
    replay.prompt(PROMPT);
    let first = replay.until_end().await;
    assert!(
        first
            .iter()
            .any(|event| matches!(event, ThreadEvent::UserMessage { text } if text == PROMPT))
    );
    assert_eq!(text(&first), "Hello, world.");
    assert_eq!(end(&first, StopReason::Completed), None);

    replay.prompt("Continue.");
    let second = replay.until_end().await;
    assert_eq!(text(&second), "Second turn.");
    assert_eq!(end(&second, StopReason::Completed), None);
}

#[tokio::test]
async fn forwards_a_command_permission_and_allowed_answer() {
    permission(
        "permission-allow.ndjson",
        json!("permission"),
        PermissionOptionKind::AllowOnce,
        "accept",
        ToolStatus::Completed,
    )
    .await;
}

#[tokio::test]
async fn forwards_a_file_permission_and_rejected_answer() {
    permission(
        "permission-reject.ndjson",
        json!(7),
        PermissionOptionKind::RejectOnce,
        "decline",
        ToolStatus::Declined,
    )
    .await;
}

async fn permission(
    file: &str,
    wire_id: Value,
    selected: PermissionOptionKind,
    decision: &str,
    status: ToolStatus,
) {
    let (before, after) = split(file, "requestApproval", true);
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        before,
        json!({"expect":{"id":wire_id,"result":{"decision":decision}}}),
        after,
    ])
    .await;
    replay.prompt(PROMPT);
    let (id, tool, choice) = loop {
        if let ThreadEvent::PermissionRequest {
            id,
            tool_call,
            options,
            target,
            ..
        } = replay.event().await
        {
            if file == "permission-allow.ndjson" {
                assert_command_target(target);
            }
            let choice = options
                .into_iter()
                .find(|option| option.kind == selected)
                .unwrap();
            break (id, tool_call, choice.id);
        }
    };
    let outcome = PermissionOutcome::Selected { option: choice };
    let _ = replay
        .engine
        .answer_fixture_permission(Command::AnswerPermission {
            reviewed_through: None,
            request: None,
            thread: replay.thread.clone(),
            id: id.clone(),
            outcome: outcome.clone(),
        });
    assert_eq!(
        replay.event().await,
        ThreadEvent::PermissionResolved {
            id,
            outcome,
            by: PermissionResolver::Person
        }
    );
    let remaining = replay.until_end().await;
    assert!(
        remaining
            .iter()
            .any(|event| matches!(event, ThreadEvent::ToolCallUpdate(update)
        if update.id == tool && update.status == Some(status)))
    );
    let reason = if decision == "cancel" {
        StopReason::Cancelled
    } else {
        StopReason::Completed
    };
    assert_eq!(end(&remaining, reason), None);
}

fn assert_command_target(target: Option<avcode_events::PermissionTarget>) {
    use avcode_events::{PermissionDescription, PermissionTarget};
    assert!(matches!(target, Some(PermissionTarget::Review {
        description: PermissionDescription::Described { tool },
        target: Some(target), ..
    }) if tool == "commandExecution" &&
        matches!(target.as_ref(), PermissionTarget::CommandLine { command } if command == "printf hello")));
}

#[tokio::test]
async fn withdraws_only_the_permission_with_the_matching_request_id_type() {
    let (before, after) = split("permission-withdrawn.ndjson", "requestApproval", true);
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        before,
        json!({"wait_file":"withdraw"}),
        after,
    ])
    .await;
    replay.prompt(PROMPT);
    let id = loop {
        if let ThreadEvent::PermissionRequest { id, .. } = replay.event().await {
            break id;
        }
    };
    std::fs::write(replay.directory.path().join("withdraw"), []).unwrap();
    assert_eq!(
        replay.event().await,
        ThreadEvent::PermissionResolved {
            id,
            outcome: PermissionOutcome::Cancelled,
            by: PermissionResolver::Person,
        }
    );
    assert_eq!(end(&replay.until_end().await, StopReason::Cancelled), None);
}

#[tokio::test]
async fn skips_malformed_and_unknown_input_and_completes_the_turn() {
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        json!({"stdout":"{malformed\n"}),
        emit("protocol-drift.ndjson"),
    ])
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(text(&events), "Still working.");
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn accept_edits_allows_a_bounded_file_change_through_the_engine() {
    let (before, after) = split("permission-reject.ndjson", "requestApproval", true);
    let mut replay = Replay::with_mode(
        "workspace-write",
        "untrusted",
        "user",
        PermissionMode::AcceptEdits,
        &[
            turn(3, PROMPT),
            before,
            json!({"expect":{"id":7,"result":{"decision":"accept"}}}),
            after,
        ],
    )
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(
        events
            .iter()
            .any(|event| matches!(event, ThreadEvent::PermissionResolved {
        by: PermissionResolver::Mode, outcome: PermissionOutcome::Selected { option }, ..
    } if option.0 == "accept"))
    );
    assert_eq!(end(&events, StopReason::Completed), None);
}
