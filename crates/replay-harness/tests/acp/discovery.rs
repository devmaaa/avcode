//! Refresh Antigravity's login through its own ACP probe and then run a turn.

use std::fs;
use std::os::unix::fs::PermissionsExt;

use avcode_engine::{DiscoveryEnvironment, ProbeEnvironment};
use avcode_events::{DiscoveryResult, Harness, Installation, LoginState, VersionState};

use super::*;

pub(super) const STAND_IN: &str = r#"#!/bin/sh
case "$*" in
  --version) printf 'custom launcher\n'; exit 0 ;;
  acp) ;;
  *) exit 70 ;;
esac
[ -z "${CLAUDECODE+x}${CODEX_THREAD_ID+x}" ] || exit 71
if [ "$PWD" = "$AVCODE_REPLAY_PROJECT" ]; then
    exec "$AVCODE_REPLAY_EXECUTABLE" "$@"
fi
IFS= read -r initialize || exit 72
case "$initialize" in *'"method":"initialize"'*) ;; *) exit 73 ;; esac
if [ -e "$HOME/signed-in" ]; then version=unknown; else version=agy_acp_server_1.5.12; fi
printf '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentInfo":{"name":"antigravity-acp","version":"%s"}}}\n' "$version"
IFS= read -r open || exit 74
case "$open" in *'"method":"session/new"'*) ;; *) exit 75 ;; esac
if [ -e "$HOME/signed-in" ]; then
    printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"probe-session"}}'
else
    printf '%s\n' '{"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"Authentication required"}}'
fi
if IFS= read -r extra; then exit 76; fi
"#;

#[tokio::test]
async fn refresh_picks_up_antigravity_sign_in_and_retains_the_validated_version() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let [home, bin, probes, project] =
        ["home", "bin", "probes", "project"].map(|name| root.join(name));
    for folder in [&home, &bin, &probes, &project] {
        fs::create_dir(folder).unwrap();
    }
    let executable = bin.join("agy");
    fs::write(&executable, STAND_IN).unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();

    let steps = turn(&project, &[message("Signed-in turn."), completed(4)]);
    fs::write(
        project.join("replay.json"),
        json!({"args":["acp"],"steps":steps}).to_string(),
    )
    .unwrap();
    let mut inputs = ProbeEnvironment::macos(home.clone(), vec![bin], probes);
    inputs.system_bins.clear();
    inputs.variables = vec![
        (
            "AVCODE_REPLAY_PROJECT".into(),
            project.clone().into_os_string(),
        ),
        (
            "AVCODE_REPLAY_EXECUTABLE".into(),
            env!("CARGO_BIN_EXE_avcode-replay-harness").into(),
        ),
        ("CLAUDECODE".into(), "enclosing".into()),
        ("CODEX_THREAD_ID".into(), "enclosing".into()),
    ];
    let (engine, mut events) =
        start(EngineConfig::default().discovery(DiscoveryEnvironment::new(inputs))).unwrap();
    let signed_out = discovered(&mut events).await;
    assert_eq!(signed_out.login, LoginState::NotSignedIn);
    assert_eq!(
        signed_out.version,
        VersionState::Known {
            version: "1.5.12".into()
        }
    );

    request_thread(&engine, &project);
    assert!(matches!(
        next(&mut events).await,
        EngineEvent::CommandRejected { .. }
    ));

    fs::write(home.join("signed-in"), "").unwrap();
    let _ = engine.send(Command::DiscoverHarnesses);
    let signed_in = discovered(&mut events).await;
    assert!(matches!(signed_in.login, LoginState::SignedIn { .. }));
    assert_eq!(signed_in.version, signed_out.version);

    request_thread(&engine, &project);
    let EngineEvent::ThreadStarted { thread, .. } = next(&mut events).await else {
        panic!("expected discovery to enable Antigravity");
    };
    let mut replay = Replay {
        directory,
        engine,
        events,
        thread: thread.id,
        next_seq: Seq::FIRST,
    };
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(end(&events, StopReason::Completed), None);
    assert_eq!(text(&events), "Signed-in turn.");
}

fn request_thread(engine: &Engine, project: &Path) {
    let _ = engine.send(Command::StartThread {
        choice: Default::default(),
        initial_prompt: None,
        request: RequestId(1),
        driver: DriverSpec::Antigravity,
        parent: None,
        working_directory: Some(project.to_str().unwrap().into()),
        permission_mode: PermissionMode::Ask,
    });
}

async fn discovered(events: &mut EngineEvents) -> Installation {
    let event = loop {
        match next(events).await {
            // A sign-in change marks the saved catalogue stale before the result.
            EngineEvent::HarnessCatalogueChanged { .. } => {}
            event => break event,
        }
    };
    let EngineEvent::DiscoveryFinished {
        result: DiscoveryResult::Completed { harnesses, .. },
    } = event
    else {
        panic!("expected isolated discovery to finish, got {event:?}");
    };
    harnesses
        .into_iter()
        .find(|result| result.harness == Harness::Antigravity)
        .unwrap()
        .installations
        .remove(0)
}
