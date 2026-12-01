use super::*;

#[tokio::test]
async fn a_hanging_probe_leaves_the_engine_responsive_and_refresh_commands_coalesce() {
    let fixture = Fixture::new();
    fixture.install_claude();
    fixture.mark("signed-in");
    fixture.mark("probe/hold");
    let (engine, mut events) = start(fixture.config()).unwrap();

    let versions = fixture.root.path().join("probe/versions");
    tokio::time::timeout(PATIENCE, async {
        while !versions.exists() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("version probe starts");
    let _ = engine.send(Command::DiscoverHarnesses);
    let _ = engine.send(Command::DiscoverHarnesses);
    assert_rejected(&engine, &mut events, &fixture.project(), "still running").await;
    assert_empty_thread_list(&engine, &mut events).await;

    fs::remove_file(fixture.root.path().join("probe/hold")).unwrap();
    completed(&mut events).await;
    assert_empty_thread_list(&engine, &mut events).await;
    assert_eq!(fs::read_to_string(versions).unwrap(), "probe\nprobe\n");
}

#[tokio::test]
async fn a_refresh_received_during_an_old_login_probe_reports_only_the_new_state() {
    let fixture = Fixture::new();
    let ready = fixture.root.path().join("ready");
    let release = fixture.root.path().join("release");
    for fifo in [&ready, &release] {
        assert!(
            std::process::Command::new("/usr/bin/mkfifo")
                .arg(fifo)
                .status()
                .unwrap()
                .success()
        );
    }
    fixture.mark("signed-in");
    fixture.executable(
        "bin/claude",
        r#"
case "$*" in
    --version) printf '2.1.281 (Claude Code)\n'; exit 0 ;;
    'auth status --json')
        if [ -e "$AVCODE_TEST_ROOT/signed-in" ]; then
            printf 'captured\n' > "$AVCODE_TEST_ROOT/ready"
            IFS= read -r proceed < "$AVCODE_TEST_ROOT/release"
            printf '%s\n' '{"loggedIn":true,"authMethod":"claude.ai"}'
        else
            printf '%s\n' '{"loggedIn":false,"authMethod":"none"}'
            exit 1
        fi
        ;;
esac
"#,
    );
    let (engine, mut events) = start(fixture.config()).unwrap();
    see_gate(&ready).await;
    fs::remove_file(fixture.root.path().join("signed-in")).unwrap();

    let _ = engine.send(Command::DiscoverHarnesses);
    assert_empty_thread_list(&engine, &mut events).await;
    release_gate(&release).await;
    let result = completed(&mut events).await;
    assert_eq!(
        result[0].preferred().unwrap().login,
        LoginState::NotSignedIn
    );
}

async fn see_gate(ready: &Path) {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;

    let mut file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
        .open(ready)
        .unwrap();
    tokio::time::timeout(PATIENCE, async {
        let mut captured = [0; 32];
        loop {
            match file.read(&mut captured) {
                Ok(0) => {}
                Ok(length) => {
                    assert_eq!(&captured[..length], b"captured\n");
                    break;
                }
                Err(error) => assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock),
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

async fn release_gate(release: &Path) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    tokio::time::timeout(PATIENCE, async {
        loop {
            let file = fs::OpenOptions::new()
                .write(true)
                .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
                .open(release);
            match file {
                Ok(mut file) => {
                    file.write_all(b"go\n").unwrap();
                    break;
                }
                Err(error) => assert_eq!(
                    error.raw_os_error(),
                    Some(rustix::io::Errno::NXIO.raw_os_error())
                ),
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}
