//! Supplies isolated probe inputs so discovery can only find the replay harness.

use std::fs;
use std::os::unix::fs::PermissionsExt;

use avcode_engine::{DiscoveryEnvironment, ProbeEnvironment};
use avcode_events::{DiscoveryResult, Harness, LoginKind, LoginState};

use super::*;

const STAND_IN: &str = r#"#!/bin/sh
case "$*" in
  --version) printf 'codex-cli 0.171.0\n' ;;
  'login status')
    if [ ! -e "$HOME/signed-in" ]; then printf 'Not logged in\n' >&2; exit 1; fi
    printf 'Logged in using ChatGPT\n' >&2
    ;;
  app-server)
    [ -z "${CODEX_THREAD_ID+x}" ] || exit 71
    [ -z "${CODEX_INTERNAL_ORIGINATOR_OVERRIDE+x}" ] || exit 72
    exec "$AVCODE_REPLAY_EXECUTABLE" "$@"
    ;;
  *) exit 73 ;;
esac
"#;

#[tokio::test]
async fn a_refresh_enables_codex_after_sign_in_and_launches_with_the_selected_environment() {
    let directory = tempfile::tempdir().unwrap();
    let home = directory.path().join("home");
    let bin = directory.path().join("bin");
    let probes = directory.path().join("probes");
    let project = directory.path().join("project");
    for folder in [&home, &bin, &probes, &project] {
        fs::create_dir(folder).unwrap();
    }
    let executable = bin.join("codex");
    fs::write(&executable, STAND_IN).unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();

    let mut steps = handshake();
    steps.extend(choice::model_list(2));
    steps.extend(open_at(3, "workspace-write", "untrusted", "user", None));
    let (_, answer) = split("answer.ndjson", "turn/started", false);
    steps.extend([turn(4, PROMPT), turn_reply(4, "turn-1"), answer]);
    let mut replay_plan = plan(&steps);
    replay_plan["env"] = json!([["AVCODE_REPLAY_VALUE", "chosen"]]);
    fs::write(project.join("replay.json"), replay_plan.to_string()).unwrap();

    let mut probes = ProbeEnvironment::macos(home.clone(), vec![bin], probes);
    probes.system_bins.clear();
    probes.variables = [
        (
            "AVCODE_REPLAY_EXECUTABLE",
            env!("CARGO_BIN_EXE_avcode-replay-harness"),
        ),
        ("AVCODE_REPLAY_VALUE", "chosen"),
        ("CODEX_THREAD_ID", "enclosing-thread"),
        ("CODEX_INTERNAL_ORIGINATOR_OVERRIDE", "enclosing-client"),
    ]
    .into_iter()
    .map(|(name, value)| (name.into(), value.into()))
    .collect();
    let config = EngineConfig::default().discovery(DiscoveryEnvironment::new(probes));
    let (engine, mut events) = start(config).unwrap();
    assert_eq!(
        discovered_codex(&mut events).await.login,
        LoginState::NotSignedIn
    );
    fs::write(home.join("signed-in"), "").unwrap();
    let _ = engine.send(Command::DiscoverHarnesses);
    let codex = discovered_codex(&mut events).await;
    assert_eq!(codex.executable, executable);
    assert_eq!(
        codex.login,
        LoginState::SignedIn {
            kind: LoginKind::SubscriptionLogin
        }
    );

    let thread = start_thread(&engine, &mut events, &project, PermissionMode::Ask).await;
    let mut replay = Replay {
        engine,
        events,
        thread,
        seq: Seq::FIRST,
        directory,
        catalogues: Vec::new(),
    };
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(end(&events, StopReason::Completed), None);
    assert_eq!(text(&events), "Hello, world.");
    // Discovery found 0.171.0 and no catalogue was held, so the driver asked.
    let [catalogue] = replay.catalogues.as_slice() else {
        panic!("expected one reported catalogue: {:?}", replay.catalogues);
    };
    assert_eq!(catalogue.harness_version.as_deref(), Some("0.171.0"));
    assert_eq!(catalogue.default_model.as_deref(), Some("large"));
}

async fn discovered_codex(events: &mut EngineEvents) -> avcode_events::Installation {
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
        .find(|result| result.harness == Harness::Codex)
        .unwrap()
        .installations
        .remove(0)
}
