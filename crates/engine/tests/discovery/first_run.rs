use avcode_events::{HarnessSet, Readiness};

use super::*;

const CODEX: &str = r#"
printf '%s\n' "$*" >> "$AVCODE_TEST_ROOT/probe-calls"
case "$*" in
  --version) printf 'codex-cli 0.171.0\n' ;;
  'login status') printf 'Logged in using ChatGPT\n' ;;
  *) exit 90 ;;
esac
"#;

#[tokio::test]
async fn a_codex_only_check_never_runs_the_other_installations() {
    let fixture = Fixture::new();
    for name in ["claude", "agy"] {
        fixture.executable(
            &format!("bin/{name}"),
            r#"printf '%s\n' "${0##*/}" >> "$AVCODE_TEST_ROOT/probe-calls"; exit 91"#,
        );
    }
    fixture.executable("bin/codex", CODEX);
    let inputs = DiscoveryEnvironment::new(fixture.probes()).checking(HarnessSet::CODEX_ONLY);
    let (engine, mut events) = start(EngineConfig::default().discovery(inputs)).unwrap();
    let harnesses = completed(&mut events).await;
    assert_eq!(harnesses[0].readiness(), &Readiness::NotChecked);
    assert_eq!(harnesses[1].readiness(), &Readiness::Ready);
    assert_eq!(harnesses[2].readiness(), &Readiness::NotChecked);
    assert_rejected(&engine, &mut events, &fixture.project(), "not included").await;
    assert_eq!(
        fs::read_to_string(fixture.root.path().join("probe-calls")).unwrap(),
        "--version\nlogin status\n"
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(100), events.recv())
            .await
            .is_err()
    );
    assert_eq!(
        fs::read_to_string(fixture.root.path().join("probe-calls")).unwrap(),
        "--version\nlogin status\n"
    );
}

#[tokio::test]
async fn a_pin_selects_a_checked_path_until_the_file_disappears() {
    let fixture = Fixture::new();
    let automatic = fixture.install_claude();
    fixture.mark("signed-in");
    let pinned = fixture.executable(
        "alternate",
        r#"
case "$*" in
  --version) printf '2.1.281 (Claude Code)\n' ;;
  'auth status --json') printf '%s\n' '{"loggedIn":false,"authMethod":"none"}'; exit 1 ;;
  *) exit 90 ;;
esac
"#,
    );
    let (engine, mut events) = start(fixture.config()).unwrap();
    assert_eq!(
        completed(&mut events).await[0]
            .preferred()
            .unwrap()
            .executable,
        automatic
    );
    engine
        .send(Command::SetHarnessPin {
            harness: Harness::ClaudeCode,
            executable: Some(pinned.clone()),
        })
        .unwrap();
    let harnesses = completed(&mut events).await;
    assert_eq!(harnesses[0].preferred().unwrap().executable, pinned);
    assert_eq!(harnesses[0].readiness(), &Readiness::SignedOut);
    assert_eq!(harnesses[0].installations.len(), 2);
    assert_rejected(&engine, &mut events, &fixture.project(), "signed out").await;

    fs::remove_file(&pinned).unwrap();
    engine.send(Command::DiscoverHarnesses).unwrap();
    let harnesses = completed(&mut events).await;
    assert_eq!(harnesses[0].cleared_pin.as_ref(), Some(&pinned));
    assert_eq!(harnesses[0].preferred().unwrap().executable, automatic);
    assert_eq!(harnesses[0].readiness(), &Readiness::Ready);
    engine.send(Command::DiscoverHarnesses).unwrap();
    assert!(completed(&mut events).await[0].cleared_pin.is_none());
    start_claude(&engine, &mut events, &fixture.project()).await;
}

#[tokio::test]
async fn the_unavailable_probe_directory_can_recover_on_refresh() {
    let fixture = Fixture::new();
    let probe = fixture.root.path().join("probe");
    fs::remove_dir(&probe).unwrap();
    let (engine, mut events) = start(fixture.config()).unwrap();
    assert!(matches!(
        next(&mut events).await,
        EngineEvent::DiscoveryFinished {
            result: DiscoveryResult::Failed {
                reason: DiscoveryFailure::ProbeDirectoryUnavailable,
                ..
            }
        }
    ));
    assert_empty_thread_list(&engine, &mut events).await;
    fs::create_dir(probe).unwrap();
    engine.send(Command::DiscoverHarnesses).unwrap();
    assert_eq!(
        completed(&mut events).await[0].readiness(),
        &Readiness::NotInstalled
    );
}
