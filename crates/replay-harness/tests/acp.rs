//! ACP v1 exchanges through the engine handle and the replay executable.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "acp/choice.rs"]
mod choice;
#[path = "acp/discovery.rs"]
mod discovery;
#[path = "acp/edge_cases.rs"]
mod edge_cases;
#[path = "acp/lifecycle.rs"]
mod lifecycle;
#[path = "acp/log_retention.rs"]
mod log_retention;
#[path = "acp/modes.rs"]
mod modes;
#[path = "acp/native.rs"]
mod native;
#[path = "acp/permissions.rs"]
mod permissions;
#[path = "acp/process.rs"]
mod process;
#[path = "acp/questions.rs"]
mod questions;
#[path = "acp/reopening.rs"]
mod reopening;
#[path = "acp/wakes.rs"]
mod wakes;

use std::path::{Path, PathBuf};
use std::time::Duration;

use avcode_engine::{AcpConfig, Engine, EngineConfig, EngineEvents, start};
use avcode_events::{
    Command, DriverSpec, EngineEvent, PermissionMode, RequestId, Seq, StopReason, ThreadEvent,
    ThreadId,
};
use serde_json::{Value, json};
use tempfile::TempDir;

const SESSION: &str = "acp-thread";
const PROMPT: &str = "Say hello.\nKeep it brief.";
#[path = "backpressure_support/mod.rs"]
mod backpressure_support;

#[path = "acp/backpressure.rs"]
mod backpressure;
const PATIENCE: Duration = Duration::from_secs(5);

struct Replay {
    directory: TempDir,
    engine: Engine,
    events: EngineEvents,
    thread: ThreadId,
    next_seq: Seq,
}

impl Replay {
    async fn start(plan: impl FnOnce(&Path) -> Vec<Value>) -> Self {
        Self::start_in(plan, PermissionMode::Ask).await
    }

    async fn start_in(plan: impl FnOnce(&Path) -> Vec<Value>, mode: PermissionMode) -> Self {
        Self::start_with(plan, mode, config).await
    }

    async fn start_with(
        plan: impl FnOnce(&Path) -> Vec<Value>,
        mode: PermissionMode,
        config: impl FnOnce(&Path) -> EngineConfig,
    ) -> Self {
        let directory = tempfile::tempdir().unwrap();
        write_plan(directory.path(), &plan(directory.path()));
        let (engine, mut events) = start(config(directory.path())).unwrap();
        let _ = engine.send(Command::StartThread {
            choice: Default::default(),
            initial_prompt: None,
            request: RequestId(1),
            driver: DriverSpec::Antigravity,
            parent: None,
            working_directory: Some(directory.path().to_str().unwrap().into()),
            permission_mode: mode,
        });
        let EngineEvent::ThreadStarted {
            thread,
            request: Some(RequestId(1)),
        } = next(&mut events).await
        else {
            panic!("expected a new Antigravity thread")
        };
        let mut replay = Self {
            directory,
            engine,
            events,
            thread: thread.id,
            next_seq: Seq::FIRST,
        };
        assert!(
            matches!(replay.event().await, ThreadEvent::PermissionModeChanged { effective, .. } if effective == mode)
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
            let (thread, entry) = loop {
                match next(&mut self.events).await {
                    EngineEvent::Thread { thread, entry } => break (thread, entry),
                    EngineEvent::HarnessCatalogueChanged { .. }
                    | EngineEvent::CommandCompleted { .. } => {}
                    event => panic!("expected thread entry, got {event:?}"),
                }
            };
            assert_eq!(thread, self.thread);
            assert_eq!(entry.seq, self.next_seq);
            self.next_seq = self.next_seq.next();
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

fn config(directory: &Path) -> EngineConfig {
    EngineConfig::default()
        .antigravity(AcpConfig::antigravity(env!(
            "CARGO_BIN_EXE_avcode-replay-harness"
        )))
        .database_path(directory.join("threads.sqlite"))
        .cancel_grace(Duration::from_secs(1))
}

async fn next(events: &mut EngineEvents) -> EngineEvent {
    tokio::time::timeout(PATIENCE, recv_without_summary(events))
        .await
        .expect("timed out")
        .expect("engine closed")
}

async fn recv_without_summary(events: &mut EngineEvents) -> Option<EngineEvent> {
    loop {
        let event = events.recv().await;
        if !matches!(event, Some(EngineEvent::ThreadSummaryChanged { .. })) {
            return event;
        }
    }
}

fn write_plan(directory: &Path, steps: &[Value]) {
    let path = std::env::var("PATH").unwrap();
    let plan = json!({"args":["acp"],"env":[["PATH", path]],"steps":steps});
    std::fs::write(directory.join("replay.json"), plan.to_string()).unwrap();
}

fn expect(id: u32, method: &str, params: &Value) -> Value {
    json!({"expect":{"jsonrpc":"2.0","id":id,"method":method,"params":params}})
}

fn stdout(message: &Value) -> Value {
    json!({"stdout":format!("{message}\n")})
}

fn response(id: u32, result: &Value) -> Value {
    stdout(&json!({"jsonrpc":"2.0","id":id,"result":result}))
}

fn recording(name: &str) -> Value {
    let base =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../engine/tests/recorded-sessions/acp");
    json!({"emit":base.join(format!("{name}.ndjson"))})
}

fn initialize() -> Value {
    expect(
        1,
        "initialize",
        &json!({
            "protocolVersion":1,
            "clientInfo":{"name":"avcode","version":env!("CARGO_PKG_VERSION")},
            "clientCapabilities":{"fs":{"readTextFile":false,"writeTextFile":false},"terminal":false,"subagents":{},"session":{"compaction":{}},"elicitation":{"form":{}}},
        }),
    )
}

fn create(directory: &Path) -> Value {
    expect(2, "session/new", &json!({"cwd":directory,"mcpServers":[]}))
}

fn reopen(id: u32, method: &str, directory: &Path) -> Value {
    expect(
        id,
        method,
        &json!({"sessionId":SESSION,"cwd":directory,"mcpServers":[]}),
    )
}

fn rpc_error(id: u32, code: i64) -> Value {
    stdout(&json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":"Private error"}}))
}

async fn wait_for_file(path: &Path) {
    tokio::time::timeout(PATIENCE, async {
        while !path.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the replay did not reach its checkpoint");
}

fn legacy_mode(id: u32, mode: &str) -> [Value; 2] {
    [
        expect(
            id,
            "session/set_mode",
            &json!({"sessionId":SESSION,"modeId":mode}),
        ),
        response(id, &json!({})),
    ]
}

fn prompt(id: u32, text: &str) -> Value {
    expect(
        id,
        "session/prompt",
        &json!({"sessionId":SESSION,"prompt":[{"type":"text","text":text}]}),
    )
}

fn turn(directory: &Path, steps: &[Value]) -> Vec<Value> {
    [
        initialize(),
        recording("initialize"),
        create(directory),
        recording("new-session"),
    ]
    .into_iter()
    .chain(legacy_mode(3, "default"))
    .chain([prompt(4, PROMPT)])
    .chain(steps.iter().cloned())
    .collect()
}

fn update(value: &Value) -> Value {
    stdout(
        &json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":SESSION,"update":value}}),
    )
}

fn message(text: &str) -> Value {
    update(&json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}))
}

fn completed(id: u32) -> Value {
    response(id, &json!({"stopReason":"end_turn"}))
}

fn text(events: &[ThreadEvent]) -> String {
    events
        .iter()
        .filter_map(|event| {
            if let ThreadEvent::MessageChunk { text } = event {
                Some(text.as_str())
            } else {
                None
            }
        })
        .collect()
}

fn end(events: &[ThreadEvent], expected: StopReason) -> Option<&str> {
    let Some(ThreadEvent::TurnEnd { reason, detail, .. }) = events.last() else {
        panic!("missing turn end: {events:?}")
    };
    assert_eq!(*reason, expected, "{detail:?}");
    detail.as_deref()
}

#[tokio::test]
async fn opens_one_process_and_reuses_its_session_and_request_sequence() {
    let mut replay = Replay::start(|dir| {
        let mut steps = turn(dir, &[recording("turn")]);
        steps.extend(legacy_mode(5, "default"));
        steps.extend([prompt(6, "More."), recording("follow-up")]);
        steps
    })
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(text(&events), "Hello, world.");
    assert!(
        events
            .iter()
            .any(|event| matches!(event, ThreadEvent::ThoughtChunk { .. }))
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, ThreadEvent::Plan { .. }))
    );
    assert_eq!(end(&events, StopReason::Completed), None);
    replay.prompt("More.");
    let events = replay.until_end().await;
    assert_eq!(text(&events), "Same harness session.");
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn an_unserved_client_method_gets_a_matching_method_not_found_response() {
    let mut replay = Replay::start(|dir| {
        let mut steps = Vec::new();
        for (id, method, params) in [
            ("read", "fs/read_text_file", json!({"sessionId":SESSION,"path":"/project/greeting.txt"})),
            ("write", "fs/write_text_file", json!({"sessionId":SESSION,"path":"/project/greeting.txt","content":"Unavailable"})),
            ("terminal", "terminal/create", json!({"sessionId":SESSION,"command":"printf","args":["unavailable"],"cwd":"/project"})),
        ] {
            steps.push(stdout(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})));
            steps.push(json!({"expect":{"jsonrpc":"2.0","id":id,
                "error":{"code":-32601,"message":"Method not found"}}}));
        }
        steps.push(recording("protocol-drift"));
        turn(dir, &steps)
    }).await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(text(&events), "Still reading.");
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn json_rpc_failure_keeps_harness_error_data_private() {
    let mut replay = Replay::start(|dir| turn(dir, &[recording("error")])).await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(text(&events), "Before the error.");
    assert_eq!(
        end(&events, StopReason::Failed),
        Some("Antigravity rejected ACP session/prompt (error -32603)")
    );
}

#[tokio::test]
async fn a_malformed_error_reply_still_finishes_the_prompt() {
    for (script, expected) in [
        (
            "no-error-message",
            "Antigravity rejected ACP session/prompt (error -32602)",
        ),
        (
            "malformed-error",
            "Antigravity rejected ACP session/prompt (error -32603)",
        ),
    ] {
        let mut replay = Replay::start(|dir| turn(dir, &[recording(script)])).await;
        replay.prompt(PROMPT);
        assert_eq!(
            end(&replay.until_end().await, StopReason::Failed),
            Some(expected)
        );
    }
}

#[tokio::test]
async fn an_unsupported_numeric_request_id_is_echoed_in_an_error() {
    let mut replay = Replay::start(|dir| turn(dir, &[
        recording("unsupported-request-ids"),
        json!({"expect":{"jsonrpc":"2.0","id":1.5,"error":{"code":-32600,"message":"Invalid request"}}}),
        json!({"expect":{"jsonrpc":"2.0","id":9223372036854775808_u64,"error":{"code":-32600,"message":"Invalid request"}}}),
        completed(4)
    ])).await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn authentication_required_points_to_the_harness_cli() {
    let mut replay = Replay::start(|dir| {
        vec![
            initialize(),
            recording("initialize"),
            create(dir),
            recording("authentication-required"),
        ]
    })
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(matches!(
        events.last(),
        Some(ThreadEvent::TurnEnd {
            failure: Some(avcode_events::TurnFailure::SignIn),
            ..
        })
    ));
    assert_eq!(
        end(&events, StopReason::Failed),
        Some("Antigravity requires authentication. Sign in using the Antigravity CLI, then retry.")
    );
}

#[tokio::test]
async fn mismatched_protocol_version_ends_the_turn_before_creating_a_session() {
    let mut replay =
        Replay::start(|_| vec![initialize(), response(1, &json!({"protocolVersion":2}))]).await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(
        end(&events, StopReason::Failed),
        Some("Antigravity returned ACP version 2. avcode requires ACP version 1.")
    );
}
