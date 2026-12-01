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
        ("exit 12", PATIENCE),
        ("exit 0", PATIENCE),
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
