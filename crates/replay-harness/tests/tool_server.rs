//! The public engine handle and a replay harness that launches the stdio bridge.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "tool_server/cases.rs"]
mod cases;
#[path = "tool_server/client.rs"]
mod client;
#[path = "tool_server/compatibility.rs"]
mod compatibility;
#[path = "tool_server/delivery.rs"]
mod delivery;
#[path = "tool_server/lifecycle.rs"]
mod lifecycle;
#[path = "tool_server/limits.rs"]
mod limits;
#[path = "tool_server/plans.rs"]
mod plans;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use avcode_engine::{
    AcpConfig, ClaudeConfig, CodexConfig, Engine, EngineConfig, EngineEvents, Script, start,
};
use avcode_events::{
    Command, DriverSpec, EngineEvent, Harness, PermissionId, PermissionMode, PermissionOptionKind,
    PermissionOutcome, RequestId, ThreadEvent, ThreadId,
};
use serde_json::{Value, json};

const REPLAY: &str = env!("CARGO_BIN_EXE_avcode-replay-harness");
const PATIENCE: Duration = Duration::from_secs(12);
const CHILD_TEXT: &str = "The child reviewed the change.";

struct Replay {
    directory: tempfile::TempDir,
    engine: Engine,
    events: EngineEvents,
    root: ThreadId,
    observed: Vec<EngineEvent>,
}

impl Replay {
    async fn start(
        driver: DriverSpec,
        mode: PermissionMode,
        body: Vec<Value>,
        wake: bool,
        child: Script,
    ) -> Self {
        Self::with_plan(driver, mode, body, wake, [(Harness::Codex, child)], true).await
    }

    async fn with_targets(
        driver: DriverSpec,
        mode: PermissionMode,
        body: Vec<Value>,
        wake: bool,
        targets: impl IntoIterator<Item = (Harness, Script)>,
    ) -> Self {
        Self::with_plan(driver, mode, body, wake, targets, false).await
    }

    async fn with_plan(
        driver: DriverSpec,
        mode: PermissionMode,
        body: Vec<Value>,
        wake: bool,
        targets: impl IntoIterator<Item = (Harness, Script)>,
        defer_bridge: bool,
    ) -> Self {
        let directory = scratch();
        let path = directory.path().canonicalize().unwrap();
        let executable = prepare_home(&path);
        let mut plan = plans::plan_with_mode(&path, &driver, mode, body, wake);
        if defer_bridge {
            let first = plan["steps"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|step| step.get("mcp_start").is_some())
                .unwrap();
            *first = json!({"mcp_prepare":first["mcp_start"]});
        }
        fs::write(path.join("replay.json"), plan.to_string()).unwrap();
        let mut config = config(&path, &executable);
        for (harness, child) in targets {
            config = config.delegation_script(harness, "review", child);
        }
        let (engine, mut events) = start(config).unwrap();
        engine
            .send(Command::StartThread {
                choice: Default::default(),
                request: RequestId(1),
                driver,
                parent: None,
                working_directory: Some(path.to_str().unwrap().into()),
                initial_prompt: Some(plans::PROMPT.into()),
                permission_mode: mode,
            })
            .unwrap();
        let EngineEvent::ThreadStarted { thread, .. } = next(&mut events).await else {
            panic!("expected a root thread")
        };
        Self {
            directory,
            engine,
            events,
            root: thread.id,
            observed: Vec::new(),
        }
    }

    async fn next(&mut self) -> EngineEvent {
        let event = next(&mut self.events).await;
        if let EngineEvent::Thread { thread, entry } = &event
            && thread == &self.root
            && let ThreadEvent::TurnEnd {
                reason: avcode_events::StopReason::Failed,
                detail,
                ..
            } = &entry.event
        {
            let replay = fs::read_to_string(self.directory.path().join("mcp-replay-error")).ok();
            panic!("Replay turn failed: {detail:?} {replay:?}");
        }
        self.observed.push(event.clone());
        event
    }

    async fn permission(
        &mut self,
        decision: PermissionOptionKind,
        grant: Option<&str>,
    ) -> PermissionId {
        let (id, options) = self.wait_permission(grant).await;
        self.answer_permission(id.clone(), options, decision);
        id
    }

    fn answer_permission(
        &self,
        id: PermissionId,
        options: Vec<avcode_events::PermissionOption>,
        decision: PermissionOptionKind,
    ) {
        let option = options
            .into_iter()
            .find(|option| option.kind == decision)
            .unwrap();
        self.engine
            .answer_fixture_permission(Command::AnswerPermission {
                reviewed_through: None,
                thread: self.root.clone(),
                id,
                outcome: PermissionOutcome::Selected { option: option.id },
                request: None,
            })
            .unwrap();
    }

    async fn wait_permission(
        &mut self,
        grant: Option<&str>,
    ) -> (PermissionId, Vec<avcode_events::PermissionOption>) {
        loop {
            if let EngineEvent::Thread { thread, entry } = self.next().await
                && thread == self.root
                && let ThreadEvent::PermissionRequest {
                    id,
                    options,
                    grant: actual,
                    ..
                } = entry.event
            {
                assert_eq!(actual.as_deref(), grant);
                return (id, options);
            }
        }
    }

    async fn finished_root(&mut self) {
        loop {
            if let EngineEvent::Thread { thread, entry } = self.next().await
                && thread == self.root
                && let ThreadEvent::TurnEnd { reason, detail, .. } = entry.event
            {
                assert_eq!(reason, avcode_events::StopReason::Completed, "{detail:?}");
                return;
            }
        }
    }

    fn registration(&self) -> PathBuf {
        PathBuf::from(fs::read_to_string(self.directory.path().join("ticket")).unwrap())
    }

    fn check_home(&self) {
        let mut contents: Vec<_> = fs::read_dir(self.directory.path().join("home"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        contents.sort();
        assert_eq!(
            contents,
            [".claude.json", ".codex", ".gemini"].map(std::ffi::OsString::from)
        );
        for path in [
            ".claude.json",
            ".codex/config.toml",
            ".gemini/settings.json",
        ] {
            assert_eq!(
                fs::read_to_string(self.directory.path().join("home").join(path)).unwrap(),
                format!("existing {path}")
            );
        }
        for folder in [".codex", ".gemini"] {
            assert_eq!(
                fs::read_dir(self.directory.path().join("home").join(folder))
                    .unwrap()
                    .count(),
                1
            );
        }
    }
}

fn config(path: &Path, executable: &Path) -> EngineConfig {
    EngineConfig::default()
        .database_path(path.join("threads.sqlite"))
        .mcp_bridge(REPLAY)
        .tool_server_base(path)
        .claude(ClaudeConfig::new(executable))
        .codex(CodexConfig::new(executable))
        .antigravity(AcpConfig::antigravity(executable))
        .script_delay_factor(0.0)
}

/// A private scratch folder short enough for a socket address: in the build
/// tree when its path fits, otherwise in the per-user temporary folder.
fn scratch() -> tempfile::TempDir {
    // The longest base that leaves room for the engine's folder and socket.
    const LONGEST_BASE: usize = 66;
    const NAME: usize = 3;
    let mut temporary = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .canonicalize()
        .unwrap();
    if temporary.as_os_str().len() + 1 + NAME > LONGEST_BASE {
        temporary = std::env::temp_dir().canonicalize().unwrap();
    }
    tempfile::Builder::new()
        .prefix("")
        .rand_bytes(NAME)
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(temporary)
        .unwrap()
}

fn prepare_home(path: &Path) -> PathBuf {
    let home = path.join("home");
    fs::create_dir_all(home.join(".codex")).unwrap();
    fs::create_dir_all(home.join(".gemini")).unwrap();
    for path in [
        ".claude.json",
        ".codex/config.toml",
        ".gemini/settings.json",
    ] {
        fs::write(home.join(path), format!("existing {path}")).unwrap();
    }
    let executable = path.join("checked-replay");
    let quote = |text: &str| format!("'{}'", text.replace('\'', "'\\''"));
    fs::write(&executable, format!(
        "#!/bin/sh\nexec /usr/bin/env -i HOME={} PATH=/usr/bin:/bin AVCODE_REPLAY_MCP_DIAGNOSTICS=1 CLAUDE_CODE_ENTRYPOINT=\"${{CLAUDE_CODE_ENTRYPOINT:-}}\" {} \"$@\"\n",
        quote(home.to_str().unwrap()), quote(REPLAY),
    )).unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    executable
}

async fn next(events: &mut EngineEvents) -> EngineEvent {
    let event = tokio::time::timeout(PATIENCE, events.recv())
        .await
        .expect("engine event in time")
        .expect("engine event");
    assert!(
        !matches!(event, EngineEvent::CommandRejected { .. }),
        "{event:?}"
    );
    event
}

fn completed_child() -> Script {
    Script::new().emit(
        Duration::ZERO,
        ThreadEvent::MessageChunk {
            text: CHILD_TEXT.into(),
        },
    )
}

fn save_ticket() -> Value {
    json!({"write":{"path":"ticket","text":"{{mcp_registration}}"}})
}
