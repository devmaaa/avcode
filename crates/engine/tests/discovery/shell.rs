use super::*;

#[tokio::test]
async fn login_shell_settings_reach_discovery_and_launch_and_are_refreshed() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.root.path().join("login bin")).unwrap();
    let shell = fixture.executable(
        "test-shell",
        r#"
[ "$1" = -l ] && [ "$2" = -i ] && [ "$3" = -c ] || exit 87
AVCODE_TEST_ROOT=${HOME%/*}
printf 'shell\n' >> "$AVCODE_TEST_ROOT/shell-calls"
printf 'PATH=/bogus\n'
printf 'SSL_CERT_FILE=/also-bogus\n' >&2
export PATH="$AVCODE_TEST_ROOT/login bin"
IFS= read -r SSL_CERT_FILE < "$AVCODE_TEST_ROOT/certificate"
export SSL_CERT_FILE
export OPENAI_API_KEY=test-shell-secret
exec /bin/sh -c "$4"
"#,
    );
    fixture.executable(
        "login bin/claude",
        &format!(
            r#"[ "$SSL_CERT_FILE" = "$AVCODE_TEST_ROOT/custom CA" ] || exit 88
[ -z "${{OPENAI_API_KEY+x}}" ] || exit 89
{}{}"#,
            PROBES.replace("$AVCODE_TEST_ROOT/bin", "$AVCODE_TEST_ROOT/login bin"),
            TURN
        ),
    );
    fixture.mark("signed-in");
    let cert = fixture.root.path().join("certificate");
    fs::write(
        &cert,
        format!("{}/custom CA\n", fixture.root.path().display()),
    )
    .unwrap();
    let inputs = DiscoveryEnvironment::new(fixture.probes()).with_login_shell(shell, PATIENCE);
    let (engine, mut events) = start(EngineConfig::default().discovery(inputs)).unwrap();

    assert!(matches!(
        completed(&mut events).await[0].preferred().unwrap().login,
        LoginState::SignedIn { .. }
    ));
    let thread = start_claude(&engine, &mut events, &fixture.project()).await;
    assert_eq!(
        turn(&engine, &mut events, thread).await,
        "Reply from claude."
    );
    assert_eq!(
        fs::read_to_string(fixture.root.path().join("shell-calls")).unwrap(),
        "shell\n"
    );

    fs::write(cert, b"no-longer-valid\n").unwrap();
    let _ = engine.send(Command::DiscoverHarnesses);
    assert!(matches!(
        completed(&mut events).await[0].preferred().unwrap().login,
        LoginState::CouldNotTell { .. }
    ));
    assert_eq!(
        fs::read_to_string(fixture.root.path().join("shell-calls")).unwrap(),
        "shell\nshell\n"
    );
}

#[tokio::test]
async fn login_shell_failure_uses_the_inherited_path() {
    let fixture = Fixture::new();
    let executable = fixture.install_claude();
    fixture.mark("signed-in");
    for (script, deadline) in [
        ("exit 12", Duration::from_millis(100)),
        ("exit 0", Duration::from_millis(100)),
        ("exec /bin/sleep 30", Duration::ZERO),
    ] {
        let shell = fixture.executable("test-shell", script);
        let inputs = DiscoveryEnvironment::new(fixture.probes()).with_login_shell(shell, deadline);
        let (_engine, mut events) = start(EngineConfig::default().discovery(inputs)).unwrap();
        let discovered = completed(&mut events).await;
        let preferred = discovered[0].preferred().unwrap();
        assert_eq!(preferred.executable, executable);
        assert!(matches!(preferred.login, LoginState::SignedIn { .. }));
    }
}

#[tokio::test]
async fn discovery_names_ignored_profile_locations_without_their_values() {
    let fixture = Fixture::new();
    fixture.install_claude();
    fixture.mark("signed-in");
    let shell = fixture.executable(
        "test-shell",
        r#"
export CODEX_HOME='~/codex-work'
exec /bin/sh -c "$4"
"#,
    );
    let inputs = DiscoveryEnvironment::new(fixture.probes()).with_login_shell(shell, PATIENCE);
    let (_engine, mut events) = start(EngineConfig::default().discovery(inputs)).unwrap();

    let EngineEvent::DiscoveryFinished {
        result: DiscoveryResult::Completed { warning, .. },
    } = next(&mut events).await
    else {
        panic!("expected discovery to complete");
    };
    assert_eq!(
        warning.as_deref(),
        Some(
            "Discovery ignored CODEX_HOME from the login shell because profile locations must use absolute paths."
        )
    );
}

#[tokio::test]
async fn a_dock_launch_asks_launchctl_once_when_the_shell_has_no_absolute_path() {
    use avcode_events::{HarnessSet, Readiness};

    let fixture = Fixture::new();
    let root = fixture.root.path();
    fs::create_dir(root.join("dock bin")).unwrap();
    fixture.executable(
        "dock bin/codex",
        r#"
case "$*" in
  --version) printf 'codex-cli 0.171.0\n' ;;
  'login status') printf 'Logged in using ChatGPT\n' ;;
  *) exit 90 ;;
esac
"#,
    );
    let shell = fixture.executable(
        "test-shell",
        r#"
export PATH=relative:
export LANG=test-locale
exec /bin/sh -c "$4"
"#,
    );
    let launchctl = fixture.executable(
        "test-launchctl",
        r#"
[ "$*" = 'getenv PATH' ] || exit 91
[ -z "${AVCODE_TEST_ROOT+x}" ] || exit 92
printf 'launchctl\n' >> ../launchctl-calls
printf 'relative::%s/dock bin\n' "${PWD%/*}"
"#,
    );
    let inputs = DiscoveryEnvironment::new(fixture.probes())
        .checking(HarnessSet::CODEX_ONLY)
        .with_login_shell(shell, PATIENCE)
        .with_launchctl(launchctl, PATIENCE);
    let (_engine, mut events) = start(EngineConfig::default().discovery(inputs)).unwrap();

    let EngineEvent::DiscoveryFinished {
        result:
            DiscoveryResult::Completed {
                harnesses,
                warning: Some(warning),
            },
    } = next(&mut events).await
    else {
        panic!("expected a result with a PATH fallback note")
    };
    assert!(warning.contains("macOS login session"));
    assert_eq!(
        harnesses[1].preferred().unwrap().executable,
        root.join("dock bin/codex")
    );
    assert_eq!(harnesses[1].readiness(), &Readiness::Ready);
    assert_eq!(
        fs::read_to_string(root.join("launchctl-calls")).unwrap(),
        "launchctl\n"
    );
}
