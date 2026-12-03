//! Discovery and thread startup through the public handle, using local stand-ins.
#![cfg(unix)]
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

#[path = "discovery/codex_only_launch.rs"]
mod codex_only_launch;
#[path = "discovery/first_run.rs"]
mod first_run;
#[path = "discovery/identity.rs"]
mod identity;
#[path = "discovery/refresh.rs"]
mod refresh;
#[path = "discovery/shell.rs"]
mod shell;
#[path = "discovery/version_floor.rs"]
mod version_floor;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::Duration;

use avcode_engine::{
    ClaudeConfig, DiscoveryEnvironment, Engine, EngineConfig, EngineEvents, ProbeEnvironment, start,
};
use avcode_events::{
    Command, DiscoveryFailure, DiscoveryResult, DriverSpec, EngineEvent, Harness, HarnessDiscovery,
    LoginKind, LoginState, PermissionMode, ProbeFailure, RejectionKind, RequestId, StopReason,
    ThreadEvent, ThreadId, VersionState,
};
use tempfile::TempDir;

const PATIENCE: Duration = Duration::from_secs(20);
const START: RequestId = RequestId(1);
const LIST: RequestId = RequestId(2);

const PROBES: &str = r#"
[ "$HOME" = "$AVCODE_TEST_ROOT/home" ] || exit 61
[ "${PATH%%:*}" = "$AVCODE_TEST_ROOT/bin" ] || exit 62
[ "${CARGO_MANIFEST_DIR+x}" != x ] || exit 63
[ "$CLAUDE_CODE_ENTRYPOINT" = avcode ] || exit 64
[ "$0" = "$AVCODE_TEST_ROOT/bin/claude" ] || exit 65
case "$*" in
  --version)
    [ "$PWD" = "$AVCODE_TEST_ROOT/probe" ] || exit 66
    printf 'probe\n' >> "$PWD/versions"
    while [ -e "$PWD/hold" ]; do /bin/sleep 0.02; done
    if IFS= read -r version < "$AVCODE_TEST_ROOT/version-output" 2>/dev/null; then
      printf '%s\n' "$version"
    else
      printf '2.1.281 (Claude Code)\n'
    fi
    exit 0
    ;;
  'auth status --json')
    [ "$PWD" = "$AVCODE_TEST_ROOT/probe" ] || exit 67
    if [ -e "$AVCODE_TEST_ROOT/signed-in" ]; then
      printf '%s\n' '{"loggedIn":true,"authMethod":"claude.ai"}'
      exit 0
    fi
    printf '%s\n' '{"loggedIn":false,"authMethod":"none"}'
    exit 1
    ;;
esac
[ "$PWD" = "$AVCODE_TEST_ROOT/project" ] || exit 68
"#;

// Exercise startup mode confirmation when initialize carries no mode.
const TURN: &str = r#"
[ "$1" = -p ] || exit 69
printf 'launch\n' >> "$AVCODE_TEST_ROOT/launches"
IFS= read -r initialize || exit 70
case "$initialize" in *'"request_id":"avcode-initialize"'*) ;; *) exit 71 ;; esac
printf '%s\n' '{"type":"control_response","response":{"request_id":"avcode-initialize","subtype":"success","response":{}}}'
IFS= read -r mode || exit 76
# Key order in the request depends on how the JSON library was built.
case "$mode" in *'"mode":"default"'*) ;; *) exit 77 ;; esac
case "$mode" in *'"subtype":"set_permission_mode"'*) ;; *) exit 78 ;; esac
mode_id=${mode#*\"request_id\":\"}
mode_id=${mode_id%%\"*}
printf '{"type":"control_response","response":{"request_id":"%s","subtype":"success","response":{"mode":"default"}}}\n' "$mode_id"
IFS= read -r prompt || exit 72
case "$prompt" in *'"content":"Hello"'*) ;; *) exit 73 ;; esac
uuid=${prompt#*\"uuid\":\"}
[ "$uuid" != "$prompt" ] || exit 74
uuid=${uuid%%\"*}
printf '{"type":"user","uuid":"%s","isReplay":true,"parent_tool_use_id":null}\n' "$uuid"
printf '{"type":"assistant","message":{"id":"stand-in-message","content":[{"type":"text","text":"Reply from %s."}]}}\n' "${0##*/}"
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"stop_reason":"end_turn"}'
while IFS= read -r extra; do exit 75; done
"#;

#[tokio::test]
async fn a_ready_second_installation_is_preferred_in_search_order() {
    for first in ["signed-out", "too-old"] {
        let fixture = Fixture::new();
        let version = if first == "too-old" {
            "2.1.280"
        } else {
            "2.1.281"
        };
        let signed_in = r#"printf '%s\n' '{"loggedIn":true,"authMethod":"claude.ai"}'"#;
        let signed_out = r#"printf '%s\n' '{"loggedIn":false,"authMethod":"none"}'; exit 1"#;
        let auth = if first == "too-old" {
            signed_in
        } else {
            signed_out
        };
        let stand_in = |version: &str, auth: &str| {
            format!(
                "case \"$*\" in --version) printf '%s\\n' '{version} (Claude Code)';; 'auth status --json') {auth};; *) exit 88;; esac"
            )
        };
        let first = fixture.executable("bin/claude", &stand_in(version, auth));
        let root = fixture.root.path();
        for folder in ["alias", "second", "third"] {
            fs::create_dir(root.join(folder)).unwrap();
        }
        symlink(&first, root.join("alias/claude")).unwrap();
        let second = fixture.executable("second/claude", &stand_in("2.1.281", signed_in));
        fixture.executable("third/claude", &stand_in("2.2.0", signed_in));
        let mut probes = fixture.probes();
        probes
            .path
            .extend(["alias", "second", "third"].map(|dir| root.join(dir)));
        let config = EngineConfig::default().discovery(DiscoveryEnvironment::new(probes));
        let (engine, mut events) = start(config).unwrap();
        let harnesses = completed(&mut events).await;
        assert_eq!(harnesses[0].installations.len(), 3);
        assert_eq!(harnesses[0].installations[0].executable, first);
        assert_eq!(harnesses[0].preferred().unwrap().executable, second);
        start_claude(&engine, &mut events, &fixture.project()).await;
    }
}

#[tokio::test]
async fn startup_reports_installations_and_a_discovered_executable_runs_a_turn() {
    let fixture = Fixture::new();
    let path = fixture.install_claude();
    fixture.mark("signed-in");
    let (engine, mut events) = start(fixture.config()).unwrap();

    let harnesses = completed(&mut events).await;
    assert_eq!(
        harnesses
            .iter()
            .map(|entry| entry.harness)
            .collect::<Vec<_>>(),
        [Harness::ClaudeCode, Harness::Codex, Harness::Antigravity]
    );
    let installation = harnesses[0].preferred().unwrap();
    assert_eq!(installation.executable, path);
    assert_eq!(installation.real_path, fixture.root.path().join("stand-in"));
    assert_eq!(
        installation.version,
        VersionState::Known {
            version: "2.1.281".into()
        }
    );
    assert_eq!(
        installation.login,
        LoginState::SignedIn {
            kind: LoginKind::SubscriptionLogin
        }
    );
    assert!(
        harnesses[1..]
            .iter()
            .all(|harness| harness.preferred().is_none())
    );

    let thread = start_claude(&engine, &mut events, &fixture.project()).await;
    assert_eq!(
        turn(&engine, &mut events, thread).await,
        "Reply from claude."
    );
}

#[tokio::test]
async fn signed_out_is_rejected_and_a_refresh_can_pick_up_a_new_login() {
    let fixture = Fixture::new();
    fixture.install_claude();
    let (engine, mut events) = start(fixture.config()).unwrap();
    assert_eq!(
        completed(&mut events).await[0].preferred().unwrap().login,
        LoginState::NotSignedIn
    );
    assert_rejected(&engine, &mut events, &fixture.project(), "signed out").await;
    assert_empty_thread_list(&engine, &mut events).await;

    fixture.mark("signed-in");
    let _ = engine.send(Command::DiscoverHarnesses);
    assert_eq!(
        completed(&mut events).await[0].preferred().unwrap().login,
        LoginState::SignedIn {
            kind: LoginKind::SubscriptionLogin
        }
    );
    start_claude(&engine, &mut events, &fixture.project()).await;
}

#[tokio::test]
async fn an_unrecognized_login_response_explains_why_claude_cannot_start() {
    let fixture = Fixture::new();
    fixture.executable(
        "bin/claude",
        r#"
case "$*" in
  --version) printf '2.1.281 (Claude Code)\n' ;;
  'auth status --json') printf 'unrecognized response\n' ;;
  *) exit 76 ;;
esac
"#,
    );
    let (engine, mut events) = start(fixture.config()).unwrap();
    assert_eq!(
        completed(&mut events).await[0].preferred().unwrap().login,
        LoginState::CouldNotTell {
            reason: ProbeFailure::UnrecognizedOutput
        },
    );
    assert_rejected(
        &engine,
        &mut events,
        &fixture.project(),
        "unrecognized response",
    )
    .await;
}

#[tokio::test]
async fn missing_harnesses_are_reported_and_claude_cannot_start() {
    let fixture = Fixture::new();
    let (engine, mut events) = start(fixture.config()).unwrap();
    let harnesses = completed(&mut events).await;
    assert_eq!(harnesses.len(), 3);
    assert!(
        harnesses
            .iter()
            .all(|harness| harness.installations.is_empty())
    );
    assert_rejected(&engine, &mut events, &fixture.project(), "was not found").await;
    assert_empty_thread_list(&engine, &mut events).await;
}

#[tokio::test]
async fn discovery_is_switched_off_by_default() {
    let (engine, mut events) = start(EngineConfig::default()).unwrap();
    assert_empty_thread_list(&engine, &mut events).await;
    let _ = engine.send(Command::DiscoverHarnesses);
    assert_eq!(
        next(&mut events).await,
        EngineEvent::DiscoveryFinished {
            result: DiscoveryResult::Disabled
        }
    );
    let folder = TempDir::new().unwrap();
    assert_rejected(
        &engine,
        &mut events,
        folder.path(),
        "discovery is switched off",
    )
    .await;
}

#[tokio::test]
async fn explicit_claude_configuration_wins_over_a_signed_out_installation() {
    let fixture = Fixture::new();
    fixture.install_claude();
    let explicit = fixture.executable("explicit", TURN);
    let config = fixture
        .config()
        .claude(ClaudeConfig::new(explicit).current_dir(fixture.project()));
    let (engine, mut events) = start(config).unwrap();
    assert_eq!(
        completed(&mut events).await[0].preferred().unwrap().login,
        LoginState::NotSignedIn
    );
    let thread = start_claude(&engine, &mut events, &fixture.project()).await;
    assert_eq!(
        turn(&engine, &mut events, thread).await,
        "Reply from explicit."
    );
}

#[tokio::test]
async fn an_invalid_environment_reports_a_discovery_failure() {
    let fixture = Fixture::new();
    let mut probes = fixture.probes();
    probes.home = "relative-home".into();
    let environment = DiscoveryEnvironment::new(probes);
    let (engine, mut events) = start(EngineConfig::default().discovery(environment)).unwrap();
    assert!(matches!(
        next(&mut events).await,
        EngineEvent::DiscoveryFinished {
            result: DiscoveryResult::Failed {
                reason: DiscoveryFailure::RelativeHome,
                ..
            },
        }
    ));
    assert_rejected(
        &engine,
        &mut events,
        &fixture.project(),
        "absolute home directory",
    )
    .await;
}

async fn next(events: &mut EngineEvents) -> EngineEvent {
    tokio::time::timeout(PATIENCE, async {
        loop {
            let event = events.recv().await;
            if !matches!(
                event,
                Some(
                    EngineEvent::ThreadSummaryChanged { .. }
                        | EngineEvent::HarnessCatalogueChanged { .. }
                )
            ) {
                break event;
            }
        }
    })
    .await
    .expect("an engine event in time")
    .expect("engine still running")
}

async fn completed(events: &mut EngineEvents) -> Vec<HarnessDiscovery> {
    let event = next(events).await;
    let EngineEvent::DiscoveryFinished {
        result: DiscoveryResult::Completed { harnesses, .. },
    } = event
    else {
        panic!("expected a completed discovery result, got {event:?}");
    };
    harnesses
}

fn request_claude(engine: &Engine, folder: &Path) {
    let _ = engine.send(Command::StartThread {
        choice: Default::default(),
        initial_prompt: None,
        request: START,
        driver: DriverSpec::Claude,
        parent: None,
        working_directory: folder.to_str().map(str::to_owned),
        permission_mode: PermissionMode::default(),
    });
}

async fn start_claude(engine: &Engine, events: &mut EngineEvents, folder: &Path) -> ThreadId {
    request_claude(engine, folder);
    let event = next(events).await;
    let EngineEvent::ThreadStarted {
        request: Some(START),
        thread,
    } = event
    else {
        panic!("expected the Claude thread to start, got {event:?}");
    };
    thread.id
}

async fn assert_rejected(
    engine: &Engine,
    events: &mut EngineEvents,
    folder: &Path,
    expected: &str,
) {
    request_claude(engine, folder);
    let event = next(events).await;
    let EngineEvent::CommandRejected {
        thread: None,
        request: Some(START),
        kind: RejectionKind::HarnessNotReady,
        reason,
        ..
    } = event
    else {
        panic!("expected a rejected command, got {event:?}");
    };
    assert!(
        reason.contains(expected),
        "expected {expected:?}, got {reason:?}"
    );
}

async fn assert_empty_thread_list(engine: &Engine, events: &mut EngineEvents) {
    let _ = engine.send(Command::ListThreads {
        include_archived: false,
        request: LIST,
    });
    assert_eq!(
        next(events).await,
        EngineEvent::ThreadList {
            request: LIST,
            threads: vec![]
        }
    );
}

async fn turn(engine: &Engine, events: &mut EngineEvents, thread: ThreadId) -> String {
    let _ = engine.send(Command::SendPrompt {
        request: None,
        thread: thread.clone(),
        text: "Hello".into(),
    });
    let mut text = String::new();
    loop {
        let event = next(events).await;
        let EngineEvent::Thread {
            thread: source,
            entry,
        } = event
        else {
            panic!("expected a thread event, got {event:?}");
        };
        assert_eq!(source, thread);
        match entry.event {
            ThreadEvent::MessageChunk { text: chunk } => text.push_str(&chunk),
            ThreadEvent::TurnEnd { reason, detail, .. } => {
                assert_eq!(reason, StopReason::Completed, "{detail:?}");
                return text;
            }
            _ => {}
        }
    }
}

struct Fixture {
    root: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        for directory in ["bin", "home", "probe", "project"] {
            fs::create_dir(root.path().join(directory)).unwrap();
        }
        Self { root }
    }

    fn probes(&self) -> ProbeEnvironment {
        let root = self.root.path();
        let mut probes = ProbeEnvironment::macos(
            root.join("home"),
            vec![root.join("bin")],
            root.join("probe"),
        );
        probes.system_bins = Vec::new();
        probes.variables = vec![("AVCODE_TEST_ROOT".into(), root.as_os_str().to_owned())];
        probes.probe_timeout = PATIENCE;
        probes
    }

    fn project(&self) -> PathBuf {
        self.root.path().join("project")
    }

    fn config(&self) -> EngineConfig {
        EngineConfig::default().discovery(DiscoveryEnvironment::new(self.probes()))
    }

    fn mark(&self, path: &str) {
        fs::write(self.root.path().join(path), "").unwrap();
    }

    fn executable(&self, name: &str, script: &str) -> PathBuf {
        let path = self.root.path().join(name);
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        path
    }

    fn install_claude(&self) -> PathBuf {
        let target = self.executable("stand-in", &format!("{PROBES}{TURN}"));
        let link = self.root.path().join("bin/claude");
        symlink(target, &link).unwrap();
        link
    }
}
