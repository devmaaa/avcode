#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use avcode_discovery::{Environment, ShellEnvironmentUnavailable as Failure, merge_login_shell};

// The stand-ins start several extra shell processes to exercise the capture protocol.
const CAPTURE_DEADLINE: Duration = Duration::from_secs(8);
const CAPTURE_LIMIT: Duration = Duration::from_secs(12);

fn shell(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    path
}

fn environment(dir: &Path) -> Environment {
    Environment::macos(
        dir.into(),
        vec!["/usr/bin".into(), "/bin".into()],
        dir.into(),
    )
}

#[tokio::test]
async fn shell_capture_bounds_output_and_cleans_up_its_group() {
    let root = tempfile::tempdir().unwrap();
    for (name, body, expected) in [
        (
            "hangs",
            r#"/bin/sleep 300 & echo $! > "$HOME/pid"; exec /bin/sleep 30"#,
            Err(Failure::TimedOut),
        ),
        ("exits-without-a-marker", "exit 0", Err(Failure::TimedOut)),
        (
            "prompts",
            r#"printf 'Update now? '; if read -r answer; then exit 90; fi; exec /bin/sh -c "$4""#,
            Ok(()),
        ),
        (
            "background-flood",
            r#"/usr/bin/yes avcode-flood & exec /bin/sh -c "$4""#,
            Ok(()),
        ),
        (
            "capture-flood",
            r#"exec /usr/bin/yes avcode-flood >&3"#,
            Err(Failure::InvalidOutput),
        ),
    ] {
        let started = Instant::now();
        let path = shell(root.path(), name, body);
        let result =
            merge_login_shell(&mut environment(root.path()), &path, CAPTURE_DEADLINE, 7).await;
        assert_eq!(result, expected, "{name}");
        assert!(started.elapsed() < CAPTURE_LIMIT, "{name}");
    }
    let pid = fs::read_to_string(root.path().join("pid")).unwrap();
    // A killed descendant can briefly remain as a zombie while init reaps it.
    let status = std::process::Command::new("/bin/ps")
        .args(["-o", "state=", "-p", pid.trim()])
        .output()
        .unwrap();
    assert!(
        !status.status.success()
            || String::from_utf8_lossy(&status.stdout)
                .trim_start()
                .starts_with('Z'),
        "shell descendant was left running"
    );
}

#[tokio::test]
async fn a_detached_process_cannot_keep_a_completed_capture_open() {
    for descriptor in ["", "3>&-"] {
        let root = tempfile::tempdir().unwrap();
        let capture = shell(
            root.path(),
            "detaching-shell",
            &format!(
                r#"
/usr/bin/perl -MPOSIX -e '
    POSIX::setsid() > 0 or exit 90;
    chdir($ENV{{HOME}}) or exit 91;
    open(my $ready, ">", "detached") or exit 92;
    close($ready);
    for (1..1000) {{
        last if -e "stop";
        select undef, undef, undef, 0.01;
    }}
    open(my $done, ">", "exited") or exit 93;
' {descriptor} &
while [ ! -f "$HOME/detached" ]; do /bin/sleep 0.01; done
exec /bin/sh -c "$4"
"#
            ),
        );
        let started = Instant::now();
        let result =
            merge_login_shell(&mut environment(root.path()), &capture, CAPTURE_DEADLINE, 7).await;
        let elapsed = started.elapsed();
        fs::write(root.path().join("stop"), "").unwrap();
        let exited = root.path().join("exited");
        tokio::time::timeout(CAPTURE_LIMIT, async {
            while !exited.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the deliberately detached stand-in shut down");
        assert_eq!(result, Ok(()));
        assert!(elapsed < CAPTURE_LIMIT);
    }
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn interactive_login_capture_preserves_the_foreground_group() {
    use std::process::{Command, Stdio};

    const ROOT: &str = "AVCODE_TEST_PTY_PROFILE";
    const TEST: &str = "interactive_login_capture_preserves_the_foreground_group";
    if let Some(profile) = std::env::var_os(ROOT) {
        let profile = PathBuf::from(profile);
        let foreground = || {
            let result = Command::new("/usr/bin/perl")
                .args(["-MPOSIX", "-e", "my $fg = POSIX::tcgetpgrp(0); die unless $fg > 0 && $fg == getpgrp(); print $fg"])
                .stdin(Stdio::inherit())
                .output()
                .unwrap();
            assert!(result.status.success(), "expected a controlling terminal");
            result.stdout
        };
        let before = foreground();
        let mut env = environment(&profile);
        env.variables = vec![("ZDOTDIR".into(), profile.into_os_string())];
        let capture = merge_login_shell(&mut env, Path::new("/bin/zsh"), CAPTURE_DEADLINE, 9).await;
        assert_eq!(foreground(), before);
        assert_eq!(capture, Ok(()));
        assert_eq!(env.path.first().unwrap(), Path::new("/avcode-probe-bin"));

        let launchctl = env.home.join("test-launchctl");
        let restored =
            avcode_discovery::merge_launchctl_path(&mut env, &launchctl, CAPTURE_DEADLINE).await;
        assert_eq!(foreground(), before);
        assert_eq!(restored, Ok(()));
        assert_eq!(
            env.path.first().unwrap(),
            Path::new("/avcode-launchctl-bin")
        );
        return;
    }

    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join(".zshrc"),
        "echo chatter-from-zshrc\nexport PATH=/avcode-probe-bin:$PATH\n",
    )
    .unwrap();
    shell(
        root.path(),
        "test-launchctl",
        r#"
[ "$*" = 'getenv PATH' ] || exit 90
exec /usr/bin/perl -e 'exit 91 if getpgrp() != $$ || open(my $tty, "<", "/dev/tty"); print "/avcode-launchctl-bin\n"'
"#,
    );
    let result = Command::new("/usr/bin/script")
        .args(["-q", "/dev/null"])
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", TEST, "--nocapture"])
        .env_clear()
        .env(ROOT, root.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let transcript = String::from_utf8_lossy(&result.stdout);
    assert!(
        result.status.success() && transcript.contains("1 passed"),
        "{transcript}"
    );
}

#[tokio::test]
async fn shell_profile_locations_must_be_absolute_and_inherited_locations_win() {
    let root = tempfile::tempdir().unwrap();
    let capture = shell(
        root.path(),
        "profile-shell",
        r#"
export CODEX_HOME="/shell/Codex Profile"
export CLAUDE_CONFIG_DIR=/shell/claude
export GEMINI_CLI_HOME=relative/gemini
exec /bin/sh -c "$4"
"#,
    );
    let mut env = environment(root.path());
    env.variables = vec![
        ("CODEX_HOME".into(), "/inherited/Codex Profile".into()),
        ("CLAUDE_CONFIG_DIR".into(), "relative/claude".into()),
    ];
    merge_login_shell(&mut env, &capture, CAPTURE_DEADLINE, 7)
        .await
        .unwrap();
    assert_eq!(env.skipped_shell_profiles(), &["GEMINI_CLI_HOME"]);
    let search = avcode_discovery::Search::new(&env).unwrap();
    for (harness, name, expected) in [
        (
            avcode_discovery::Harness::Codex,
            "CODEX_HOME",
            Some("/inherited/Codex Profile"),
        ),
        (
            avcode_discovery::Harness::ClaudeCode,
            "CLAUDE_CONFIG_DIR",
            Some("/shell/claude"),
        ),
        (
            avcode_discovery::Harness::Antigravity,
            "GEMINI_CLI_HOME",
            None,
        ),
    ] {
        let variables = search
            .launch_variables(harness, Path::new("/stand-in"))
            .unwrap();
        let profile = variables.iter().find(|(key, _)| key == name);
        assert_eq!(profile.and_then(|(_, value)| value.to_str()), expected);
    }
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn login_profiles_can_use_the_terminal_and_start_background_jobs() {
    for (name, profile) in [
        ("stdin", "read -r answer"),
        ("tty", "read -r answer < /dev/tty"),
        ("bg-job", "/bin/sleep 300 &"),
        ("disowned-job", "/bin/sleep 300 &!"),
        ("disown", "/bin/sleep 300 &\ndisown"),
        ("monitor", "setopt monitor\n/bin/sleep 300 &"),
    ] {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join(".zshrc"),
            format!(
                "{profile}\nexport PATH=/avcode-profile-bin:$PATH\nexport CODEX_HOME=~/codex-work\n"
            ),
        )
        .unwrap();
        let mut env = environment(root.path());
        env.variables = vec![("ZDOTDIR".into(), root.path().as_os_str().to_owned())];
        assert_eq!(
            merge_login_shell(&mut env, Path::new("/bin/zsh"), CAPTURE_DEADLINE, 9).await,
            Ok(()),
            "{name}"
        );
        assert_eq!(env.path[0], Path::new("/avcode-profile-bin"), "{name}");
        assert!(env.variables.iter().any(|(name, value)| {
            name == "CODEX_HOME" && value == root.path().join("codex-work").as_os_str()
        }));
    }
}

#[tokio::test]
async fn only_the_current_capture_markers_count_and_later_output_is_ignored() {
    let root = tempfile::tempdir().unwrap();
    let capture = shell(
        root.path(),
        "noisy-shell",
        r#"
printf 'avcode-00000000000000000000000000000006-begin\0PATH=/forged\0avcode-00000000000000000000000000000006-end\0' >&3
export PATH=/captured
/bin/sh -c "$4"
/usr/bin/head -c 33000 /dev/zero >&3
exit 0
"#,
    );
    let mut env = environment(root.path());
    assert_eq!(
        merge_login_shell(&mut env, &capture, CAPTURE_DEADLINE, 7).await,
        Ok(())
    );
    assert_eq!(env.path[0], Path::new("/captured"));
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn profile_jobs_can_finish_until_the_original_deadline() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join(".zshrc"),
        r#"
{ /bin/sleep 0.4; printf done > "$ZDOTDIR/short"; } &!
{ /bin/sleep 0.4; printf done > "$ZDOTDIR/normal"; } 3>&- &
/bin/sleep 300 &
echo $! > "$ZDOTDIR/pid"
export CODEX_HOME=/probe/codex
"#,
    )
    .unwrap();
    let mut env = environment(root.path());
    env.variables = vec![("ZDOTDIR".into(), root.path().as_os_str().to_owned())];
    let started = Instant::now();
    assert_eq!(
        merge_login_shell(&mut env, Path::new("/bin/zsh"), CAPTURE_DEADLINE, 11).await,
        Ok(())
    );
    assert!(started.elapsed() < CAPTURE_DEADLINE);
    assert!(
        env.variables
            .iter()
            .any(|(key, value)| key == "CODEX_HOME" && value == "/probe/codex")
    );
    tokio::time::sleep_until(tokio::time::Instant::from_std(
        started + CAPTURE_DEADLINE + Duration::from_millis(200),
    ))
    .await;
    let pid = fs::read_to_string(root.path().join("pid")).unwrap();
    let status = std::process::Command::new("/bin/ps")
        .args(["-o", "state=", "-p", pid.trim()])
        .output()
        .unwrap();
    assert!(
        !status.status.success()
            || String::from_utf8_lossy(&status.stdout)
                .trim_start()
                .starts_with('Z'),
        "the long profile job survived its deadline"
    );
    assert!(
        root.path().join("short").exists(),
        "the short disowned job did not finish"
    );
    assert!(
        root.path().join("normal").exists(),
        "the short job that closed fd 3 did not finish"
    );
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn the_profile_deadline_survives_the_caller_exiting() {
    const HOME: &str = "AVCODE_PROFILE_EXIT_TEST_HOME";
    if let Some(root) = std::env::var_os(HOME) {
        let root = PathBuf::from(root);
        let mut env = environment(&root);
        env.variables = vec![("ZDOTDIR".into(), root.into_os_string())];
        let started = Instant::now();
        assert_eq!(
            merge_login_shell(&mut env, Path::new("/bin/zsh"), CAPTURE_DEADLINE, 9).await,
            Ok(())
        );
        assert!(started.elapsed() < CAPTURE_DEADLINE);
        std::process::exit(0);
    }

    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join(".zshrc"),
        r#"
{ /bin/sleep 0.4; printf done > "$ZDOTDIR/short"; } 3>&- &!
/bin/sleep 300 3>&- &!
echo $! > "$ZDOTDIR/pid"
"#,
    )
    .unwrap();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "the_profile_deadline_survives_the_caller_exiting",
        ])
        .env(HOME, root.path())
        .output()
        .unwrap();
    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stdout)
    );
    let pid = fs::read_to_string(root.path().join("pid")).unwrap();
    // Capture starts inside the child test process. Time spent launching that
    // executable is outside the watchdog's deadline.
    let until = Instant::now() + CAPTURE_LIMIT;
    loop {
        let status = std::process::Command::new("/bin/ps")
            .args(["-o", "state=", "-p", pid.trim()])
            .output()
            .unwrap();
        if !status.status.success()
            || String::from_utf8_lossy(&status.stdout)
                .trim_start()
                .starts_with('Z')
        {
            break;
        }
        assert!(
            Instant::now() < until,
            "the profile job survived the calling process and its watchdog"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(root.path().join("short").exists());
}
