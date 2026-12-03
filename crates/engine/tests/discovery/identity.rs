use super::*;

#[tokio::test]
async fn replacement_after_discovery_is_refused_until_a_fresh_probe() {
    let fixture = Fixture::new();
    let path = fixture.install_claude();
    fixture.mark("signed-in");
    let (engine, mut events) = start(fixture.config()).unwrap();
    completed(&mut events).await;

    let replacement = fixture.executable(
        "replacement",
        r#"
if [ "$*" = '--version' ]; then printf 'different program\n'; exit 0; fi
if [ "$*" = 'auth status --json' ]; then exit 1; fi
printf 'launched\n' > "$AVCODE_TEST_ROOT/unprobed-launch"
exit 23
"#,
    );
    fs::rename(replacement, &path).unwrap();
    assert_rejected(&engine, &mut events, &fixture.project(), "changed").await;
    assert!(!fixture.root.path().join("unprobed-launch").exists());

    let _ = engine.send(Command::DiscoverHarnesses);
    let result = completed(&mut events).await;
    assert!(matches!(
        result[0].preferred().unwrap().version,
        VersionState::CouldNotTell { .. }
    ));
    assert_rejected(&engine, &mut events, &fixture.project(), "Could not check").await;
    assert!(!fixture.root.path().join("unprobed-launch").exists());
}

#[tokio::test]
async fn an_open_thread_rechecks_before_spawn_and_uses_the_refreshed_plan() {
    let fixture = Fixture::new();
    let path = fixture.install_claude();
    fixture.mark("signed-in");
    let (engine, mut events) = start(fixture.config()).unwrap();
    completed(&mut events).await;
    let thread = start_claude(&engine, &mut events, &fixture.project()).await;
    let replacement = fixture.executable(
        "replacement",
        &format!(
            r#"
if [ "$1" = -p ]; then printf 'launched\n' >> "$AVCODE_TEST_ROOT/replacement-launch"; fi
{PROBES}{TURN}
"#
        ),
    );
    fs::rename(replacement, path).unwrap();

    let _ = engine.send(Command::SendPrompt {
        request: None,
        thread: thread.clone(),
        text: "Hello".into(),
    });
    loop {
        if let EngineEvent::Thread { entry, .. } = next(&mut events).await
            && let ThreadEvent::TurnEnd {
                reason,
                failure,
                detail,
                ..
            } = entry.event
        {
            assert_eq!(reason, StopReason::Failed);
            assert!(detail.unwrap().contains("executable changed"));
            assert_eq!(failure, Some(avcode_events::TurnFailure::DiscoveryStale));
            break;
        }
    }
    let marker = fixture.root.path().join("replacement-launch");
    assert!(!marker.exists());
    let _ = engine.send(Command::DiscoverHarnesses);
    completed(&mut events).await;
    assert_eq!(
        turn(&engine, &mut events, thread).await,
        "Reply from claude."
    );
    assert_eq!(fs::read_to_string(marker).unwrap(), "launched\n");
}

#[tokio::test]
async fn a_refresh_does_not_switch_an_open_session_to_another_installation() {
    let fixture = Fixture::new();
    let path = fixture.install_claude();
    fixture.mark("signed-in");
    let (engine, mut events) = start(fixture.config()).unwrap();
    completed(&mut events).await;
    let thread = start_claude(&engine, &mut events, &fixture.project()).await;
    assert!(matches!(
        next(&mut events).await,
        EngineEvent::Thread { .. }
    ));

    let folder = fixture.root.path().join("home/.local/bin");
    fs::create_dir_all(&folder).unwrap();
    let alternate = fixture.executable(
        "home/.local/bin/claude",
        r#"
case "$*" in
  --version) printf '2.1.281 (Claude Code)\n'; exit 0 ;;
  'auth status --json') printf '%s\n' '{"loggedIn":true,"authMethod":"claude.ai"}'; exit 0 ;;
esac
printf 'alternate launch\n' > "$AVCODE_TEST_ROOT/alternate-launch"
exit 1
"#,
    );
    fs::remove_file(path).unwrap();
    engine.send(Command::DiscoverHarnesses).unwrap();
    let discovered = completed(&mut events).await;
    assert_eq!(discovered[0].preferred().unwrap().executable, alternate);

    engine
        .send(Command::SendPrompt {
            request: None,
            thread,
            text: "Hello".into(),
        })
        .unwrap();
    loop {
        if let EngineEvent::Thread { entry, .. } = next(&mut events).await
            && let ThreadEvent::TurnEnd {
                reason,
                failure,
                detail,
                ..
            } = entry.event
        {
            assert_eq!(reason, StopReason::Failed);
            assert!(detail.unwrap().contains("another installation"));
            assert_eq!(failure, Some(avcode_events::TurnFailure::SelectionChanged));
            break;
        }
    }
    assert!(!fixture.root.path().join("alternate-launch").exists());
}
