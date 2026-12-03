//! Unknown and unsupported versions through discovery and thread admission.

use super::*;

fn version(fixture: &Fixture, reported: &str) {
    fs::write(
        fixture.root.path().join("version-output"),
        format!("{reported}\n"),
    )
    .unwrap();
}

#[tokio::test]
async fn an_old_claude_is_reported_as_needing_an_update_and_never_launches() {
    let fixture = Fixture::new();
    fixture.install_claude();
    fixture.mark("signed-in");
    version(&fixture, "2.1.280 (Claude Code)");
    let (engine, mut events) = start(fixture.config()).unwrap();
    let discovered = completed(&mut events).await;
    assert_eq!(
        discovered[0].preferred().unwrap().version,
        VersionState::UpdateNeeded {
            version: "2.1.280".into(),
            minimum: "2.1.281".into(),
        }
    );
    engine
        .send(Command::StartThread {
            choice: Default::default(),
            initial_prompt: Some("Hello".into()),
            request: START,
            driver: DriverSpec::Claude,
            parent: None,
            working_directory: fixture.project().to_str().map(str::to_owned),
            permission_mode: PermissionMode::Ask,
        })
        .unwrap();
    assert!(matches!(
        next(&mut events).await,
        EngineEvent::CommandRejected {
            request: Some(START),
            kind: RejectionKind::HarnessUpdateNeeded,
            ..
        }
    ));
    assert_empty_thread_list(&engine, &mut events).await;
    assert!(!fixture.root.path().join("launches").exists());
}

#[tokio::test]
async fn unrecognized_claude_version_output_allows_a_signed_in_installation() {
    let fixture = Fixture::new();
    fixture.install_claude();
    fixture.mark("signed-in");
    version(&fixture, "Claude Code development checkout");
    let (engine, mut events) = start(fixture.config()).unwrap();
    let discovered = completed(&mut events).await;
    assert_eq!(
        discovered[0].preferred().unwrap().version,
        VersionState::CouldNotTell {
            reason: ProbeFailure::UnrecognizedOutput,
        }
    );
    let thread = start_claude(&engine, &mut events, &fixture.project()).await;
    assert_eq!(
        turn(&engine, &mut events, thread).await,
        "Reply from claude."
    );
}

#[tokio::test]
async fn a_refresh_can_reject_a_prompt_before_the_thread_saves_it() {
    let fixture = Fixture::new();
    fixture.install_claude();
    fixture.mark("signed-in");
    let (engine, mut events) = start(fixture.config()).unwrap();
    completed(&mut events).await;
    let thread = start_claude(&engine, &mut events, &fixture.project()).await;

    assert!(matches!(
        next(&mut events).await,
        EngineEvent::Thread { .. }
    ));
    version(&fixture, "2.1.280 (Claude Code)");
    engine.send(Command::DiscoverHarnesses).unwrap();
    completed(&mut events).await;
    engine
        .send(Command::SendPrompt {
            thread: thread.clone(),
            text: "Hello".into(),
            request: Some(LIST),
        })
        .unwrap();
    assert!(
        matches!(next(&mut events).await, EngineEvent::CommandRejected {
        thread: Some(id), request: Some(LIST), kind: RejectionKind::HarnessUpdateNeeded, ..
    } if id == thread)
    );
    assert!(!fixture.root.path().join("launches").exists());
}

#[tokio::test]
async fn a_floor_prerelease_gives_its_reason_and_a_released_installation_is_preferred() {
    use avcode_events::{HarnessSet, Readiness};

    let fixture = Fixture::new();
    let first = fixture.executable(
        "bin/codex",
        "case \"$*\" in --version) echo 'codex-cli 0.171.0-alpha.13.2';; 'login status') echo 'Logged in using ChatGPT';; *) exit 90;; esac",
    );
    let later = fixture.root.path().join("later");
    fs::create_dir(&later).unwrap();
    let mut probes = fixture.probes();
    probes.path.push(later);
    let inputs = DiscoveryEnvironment::new(probes).checking(HarnessSet::CODEX_ONLY);
    let (engine, mut events) = start(EngineConfig::default().discovery(inputs)).unwrap();

    let found = completed(&mut events).await;
    let Readiness::UpdateNeeded { reason } = found[1].readiness() else {
        panic!("the floor pre-release should be refused");
    };
    assert!(reason.contains("pre-release"), "{reason}");
    assert!(reason.contains("0.171.0"), "{reason}");
    assert!(reason.contains("automatically"), "{reason}");

    let released = fixture.executable(
        "later/codex",
        "case \"$*\" in --version) echo 'codex-cli 0.171.0';; 'login status') echo 'Logged in using ChatGPT';; *) exit 90;; esac",
    );
    engine.send(Command::DiscoverHarnesses).unwrap();
    let found = completed(&mut events).await;
    let codex = &found[1];
    assert_eq!(codex.installations[0].executable, first);
    assert_eq!(codex.preferred().unwrap().executable, released);
    assert!(codex.readiness().ready());
}
