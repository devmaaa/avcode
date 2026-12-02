#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::Duration;

use avcode_discovery::{
    Environment, Harness, LaunchFailure, LoginKind, LoginState, ProbeFailure, Search, VersionState,
    discover,
};
use tempfile::TempDir;

const CLAUDE: &str = r#"
[ "$HOME" = "${PWD%/*}/home" ] || exit 62
[ -z "${CARGO_MANIFEST_DIR+x}" ] || exit 63
case "$*" in
  --version) printf '2.1.118 (Claude Code)\n' ;;
  'auth status --json') printf '%s\n' '{"loggedIn":true,"authMethod":"claude.ai"}' ;;
  *) exit 64 ;;
esac
"#;

const CLAUDE_SIGNED_OUT: &str = r#"
case "$*" in
  --version) printf '2.1.117 (Claude Code)\n' ;;
  'auth status --json') printf '%s\n' '{"loggedIn":false,"authMethod":"none"}'; exit 1 ;;
  *) exit 64 ;;
esac
"#;

const CODEX: &str = r#"
case "$*" in
  --version) printf 'codex-cli 0.171.0\n' ;;
  'login status') printf 'Logged in using ChatGPT\n' >&2 ;;
  *) exit 64 ;;
esac
"#;

const CODEX_SIGNED_OUT: &str = r#"
case "$*" in
  --version) printf 'codex-cli 0.170.0\n' ;;
  'login status') printf 'Not logged in\n' >&2; exit 1 ;;
  *) exit 64 ;;
esac
"#;

const ACP_INITIALIZE: &str = r#"
case "$*" in
  --version) printf '1.5.12\n'; exit 0 ;;
  'acp') [ "$AGY_CLI_DISABLE_AUTO_UPDATE" = true ] || exit 64 ;;
  *) exit 64 ;;
esac
IFS= read -r request || exit 64
case "$request" in *'"method":"initialize"'*) ;; *) exit 65 ;; esac
case "$request" in *'"name":"avcode"'*) ;; *) exit 66 ;; esac
case "$request" in *'"protocolVersion":1'*) ;; *) exit 67 ;; esac
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"authMethods":[{"id":"oauth-personal","name":"Google"}]}}'
IFS= read -r request || exit 68
case "$request" in *'"method":"session/new"'*) ;; *) exit 69 ;; esac
case "$request" in *'"mcpServers":[]'*) ;; *) exit 70 ;; esac
case "$request" in *'"cwd":"'"$PWD"'"'*) ;; *) exit 71 ;; esac
"#;

const ACP_SIGNED_IN: &str = r#"
printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{}}'
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"stand-in-session"}}'
if IFS= read -r extra; then exit 72; fi
"#;

const ACP_SIGNED_OUT: &str = r#"
printf '%s\n' '{"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"Authentication required"}}'
if IFS= read -r extra; then exit 72; fi
"#;

const WAIT_FOR_CHILD: &str = r#"
/bin/sleep 60 </dev/null >/dev/null 2>&1 &
printf '%s\n' "$!" > child.pid
wait
"#;

#[tokio::test]
async fn distinguishes_all_three_signed_in_and_signed_out_statuses() {
    let fixture = Fixture::new();
    let cases = [
        (
            CLAUDE,
            CODEX,
            ACP_SIGNED_IN,
            [
                LoginState::SignedIn {
                    kind: LoginKind::SubscriptionLogin,
                },
                LoginState::SignedIn {
                    kind: LoginKind::SubscriptionLogin,
                },
                LoginState::SignedIn {
                    kind: LoginKind::Unspecified,
                },
            ],
        ),
        (
            CLAUDE_SIGNED_OUT,
            CODEX_SIGNED_OUT,
            ACP_SIGNED_OUT,
            [LoginState::NotSignedIn; 3],
        ),
    ];
    for (claude, codex, acp_reply, expected) in cases {
        fixture.install("bin/claude", claude);
        fixture.install("bin/codex", codex);
        fixture.install("bin/agy", &format!("{ACP_INITIALIZE}{acp_reply}"));
        let result = discover(&fixture.environment).await.unwrap();
        assert_eq!(
            result.map(|harness| harness.preferred().unwrap().login),
            expected
        );
    }
}

#[tokio::test]
async fn uses_the_validated_antigravity_handshake_version_when_the_launcher_cannot_report_it() {
    let fixture = Fixture::new();
    for (agent_info, expected) in [
        (
            r#"{"name":"antigravity-acp","version":"agy_acp_server_1.5.12"}"#,
            Some("1.5.12"),
        ),
        (r#"{"name":"antigravity-acp","version":"unknown"}"#, None),
        (r#"{"name":"an-unrelated-agent","version":"1.5.12"}"#, None),
    ] {
        let initialize = ACP_INITIALIZE
            .replace("printf '1.5.12", "printf 'custom launcher")
            .replace(
                r#""protocolVersion":1,"authMethods""#,
                &format!(r#""protocolVersion":1,"agentInfo":{agent_info},"authMethods""#),
            );
        fixture.install("bin/agy", &format!("{initialize}{ACP_SIGNED_IN}"));
        let [_, _, agy] = discover(&fixture.environment).await.unwrap();
        let installation = agy.preferred().unwrap();
        assert_eq!(
            installation.version,
            expected.map_or(
                VersionState::CouldNotTell {
                    reason: ProbeFailure::UnrecognizedOutput
                },
                |version| VersionState::Known {
                    version: version.into()
                },
            ),
        );
        assert_eq!(
            installation.login,
            LoginState::SignedIn {
                kind: LoginKind::Unspecified
            },
        );
    }
}

#[tokio::test]
async fn preserves_path_precedence_and_probes_distinct_installations() {
    let fixture = Fixture::new();
    let native = fixture.install("home/.local/bin/claude", CLAUDE);
    let first = fixture.install("bin/claude", CLAUDE_SIGNED_OUT);
    let alias = fixture.environment.home.join(".claude/local/claude");
    fs::create_dir_all(alias.parent().unwrap()).unwrap();
    symlink(&first, &alias).unwrap();
    let non_executable = fixture.install("system/claude", CLAUDE);
    fs::set_permissions(non_executable, fs::Permissions::from_mode(0o600)).unwrap();
    let agy = fixture.install(
        "home/.gemini/bin/agy",
        &format!("{ACP_INITIALIZE}{ACP_SIGNED_IN}"),
    );

    let [claude, codex, antigravity] = discover(&fixture.environment).await.unwrap();
    assert_eq!(claude.harness, Harness::ClaudeCode);
    assert_eq!(claude.installations.len(), 2);
    let preferred = claude.preferred().unwrap();
    assert_eq!(preferred.executable, first);
    assert_eq!(preferred.real_path, first.canonicalize().unwrap());
    assert_eq!(
        preferred.version,
        VersionState::Known {
            version: "2.1.117".into()
        }
    );
    assert_eq!(preferred.login, LoginState::NotSignedIn);
    assert_eq!(
        claude.installations[1].real_path,
        native.canonicalize().unwrap()
    );
    assert_eq!(
        claude.installations[1].login,
        LoginState::SignedIn {
            kind: LoginKind::SubscriptionLogin
        }
    );
    assert_eq!(codex.harness, Harness::Codex);
    assert!(codex.installations.is_empty());
    assert_eq!(antigravity.preferred().unwrap().executable, agy);
}

#[tokio::test]
async fn probes_an_explicit_non_path_shim_as_configured() {
    let fixture = Fixture::new();
    let shim = fixture.install(
        "selected bin/custom-launcher",
        &format!(
            r#"case "$0" in */custom-launcher) ;; *) exit 64 ;; esac
{CODEX}"#
        ),
    );
    let other = fixture.install("bin/codex", CODEX_SIGNED_OUT);
    let [_, result, _] = Search::new(&fixture.environment)
        .unwrap()
        .with_executable(Harness::Codex, &shim)
        .discover()
        .await;
    assert_eq!(result.preferred().unwrap().executable, shim);
    assert!(matches!(
        result.preferred().unwrap().login,
        LoginState::SignedIn { .. }
    ));
    assert_eq!(result.installations[1].executable, other);
}

#[tokio::test]
async fn discovers_node_installations_without_a_terminal_path() {
    let fixture = Fixture::new();
    let older = fixture.install("home/.nvm/versions/node/v9.0.0/bin/codex", CODEX_SIGNED_OUT);
    let newer = fixture.install(
        "home/.nvm/versions/node/v20.0.0/bin/codex",
        &format!("[ \"${{PATH%%:*}}\" = \"${{0%/*}}\" ] || exit 64\n{CODEX}"),
    );
    let [_, codex, _] = discover(&fixture.environment).await.unwrap();
    assert_eq!(codex.preferred().unwrap().executable, newer);
    assert_eq!(
        codex.preferred().unwrap().login,
        LoginState::SignedIn {
            kind: LoginKind::SubscriptionLogin
        }
    );
    assert_eq!(codex.installations[1].executable, older);
}

#[tokio::test]
async fn probes_omit_inherited_harness_session_markers_and_keep_other_settings() {
    let mut fixture = Fixture::new();
    fixture.environment.variables = [
        ("CLAUDECODE", "enclosing"),
        ("CLAUDE_CODE_MESSAGING_TOKEN", "synthetic"),
        ("CLAUDE_EFFORT", "enclosing"),
        ("CODEX_THREAD_ID", "enclosing"),
        ("CODEX_INTERNAL_ORIGINATOR_OVERRIDE", "enclosing"),
        ("HTTPS_PROXY", "https://proxy.example"),
        ("AGY_EXAMPLE_PREFERENCE", "preserved"),
    ]
    .into_iter()
    .map(|(name, value)| (name.into(), value.into()))
    .collect();
    let checks = r#"
[ -z "${CLAUDECODE+x}${CLAUDE_CODE_MESSAGING_TOKEN+x}${CLAUDE_EFFORT+x}" ] || exit 61
[ -z "${CODEX_THREAD_ID+x}${CODEX_INTERNAL_ORIGINATOR_OVERRIDE+x}" ] || exit 62
[ "$HTTPS_PROXY" = https://proxy.example ] || exit 63
case "${0##*/}" in
  codex) [ -z "${AGY_EXAMPLE_PREFERENCE+x}" ] || exit 64 ;;
  *) [ "$AGY_EXAMPLE_PREFERENCE" = preserved ] || exit 64 ;;
esac
"#;
    fixture.install("bin/claude", &format!("{checks}{CLAUDE}"));
    fixture.install("bin/codex", &format!("{checks}{CODEX}"));
    fixture.install(
        "bin/agy",
        &format!("{checks}{ACP_INITIALIZE}{ACP_SIGNED_IN}"),
    );
    for harness in discover(&fixture.environment).await.unwrap() {
        assert!(matches!(
            harness.preferred().unwrap().login,
            LoginState::SignedIn { .. }
        ));
    }
}

#[tokio::test]
async fn rejects_garbage_and_unexpected_exit_codes() {
    let fixture = Fixture::new();
    fixture.install("bin/claude", "printf 'garbage'\n");
    fixture.install(
        "bin/codex",
        r#"
case "$*" in
  --version) printf 'codex-cli 0.171.0\n' ;;
  'login status') printf 'Logged in using ChatGPT\n' >&2; exit 8 ;;
esac
"#,
    );
    fixture.install(
        "bin/agy",
        &format!("{ACP_INITIALIZE}{ACP_SIGNED_IN}\nexit 9"),
    );
    let [claude, codex, agy] = discover(&fixture.environment).await.unwrap();
    assert_eq!(
        claude.preferred().unwrap().version,
        VersionState::CouldNotTell {
            reason: ProbeFailure::UnrecognizedOutput
        }
    );
    assert_eq!(
        claude.preferred().unwrap().login,
        LoginState::CouldNotTell {
            reason: ProbeFailure::UnrecognizedOutput
        }
    );
    assert_eq!(
        codex.preferred().unwrap().login,
        LoginState::CouldNotTell {
            reason: ProbeFailure::UnexpectedExit { code: Some(8) }
        }
    );
    assert_eq!(
        agy.preferred().unwrap().login,
        LoginState::CouldNotTell {
            reason: ProbeFailure::UnexpectedExit { code: Some(9) }
        }
    );
}

#[tokio::test]
async fn bounds_captured_output_and_unterminated_acp_frames() {
    let fixture = Fixture::new();
    let flood = "while :; do printf '%04096d' 0; done";
    fixture.install("bin/claude", &format!("{flood} >&2"));
    fixture.install("bin/agy", &format!("{ACP_INITIALIZE}{flood}"));
    let [claude, _, agy] = discover(&fixture.environment).await.unwrap();
    assert_eq!(
        claude.preferred().unwrap().version,
        VersionState::CouldNotTell {
            reason: ProbeFailure::OutputLimit
        }
    );
    assert_eq!(
        agy.preferred().unwrap().login,
        LoginState::CouldNotTell {
            reason: ProbeFailure::OutputLimit
        }
    );
}

#[tokio::test]
async fn reports_safe_launcher_reasons_from_version_and_acp_probes() {
    let fixture = Fixture::new();
    fixture.install(
        "bin/codex",
        r#"
printf 'Error: Missing optional dependency @openai/codex-darwin-arm64 at /private/package\n' >&2
exit 1
"#,
    );
    fixture.install(
        "bin/agy",
        r#"
if [ "$1" = --version ]; then printf '1.5.12\n'; exit 0; fi
printf "error: unexpected argument 'acp' found\n" >&2
exit 1
"#,
    );
    let [_, codex, agy] = Search::new(&fixture.environment).unwrap().inspect().await;
    assert_eq!(
        codex.evidence[0].launch_failure,
        Some(LaunchFailure::MissingNativePackage)
    );
    assert_eq!(
        agy.evidence[0].launch_failure,
        Some(LaunchFailure::UnsupportedCommand)
    );
    assert!(
        !codex.evidence[0]
            .launch_failure
            .unwrap()
            .message()
            .contains("/private/")
    );
}

#[tokio::test]
async fn initialization_alone_leaves_login_indeterminate() {
    let mut fixture = Fixture::new();
    // Long enough for the version probe to answer on a busy machine; the
    // probe under test still has to run into it.
    fixture.environment.probe_timeout = Duration::from_millis(1500);
    fixture.install("bin/agy", &format!("{ACP_INITIALIZE}{WAIT_FOR_CHILD}"));
    let [_, _, agy] = discover(&fixture.environment).await.unwrap();
    assert_eq!(
        agy.preferred().unwrap().login,
        LoginState::CouldNotTell {
            reason: ProbeFailure::TimedOut
        }
    );
    assert_child_terminated(&fixture.environment.probe_directory).await;
}

#[tokio::test]
async fn acp_peers_that_exit_on_eof_and_wait_for_termination_are_both_cleaned_up() {
    for waits in [false, true] {
        let fixture = Fixture::new();
        let (before_eof, after_eof) = if waits {
            (
                r#"
/bin/sleep 60 </dev/null >/dev/null 2>&1 &
printf '%s\n' "$!" > child.pid
"#,
                "wait",
            )
        } else {
            ("", "exit 0")
        };
        fixture.install(
            "bin/agy",
            &format!(
                r#"{ACP_INITIALIZE}
printf '%s\n' "$$" > leader.pid
{before_eof}
{ACP_SIGNED_IN}
{after_eof}
"#
            ),
        );
        let [_, _, agy] = discover(&fixture.environment).await.unwrap();
        assert!(matches!(
            agy.preferred().unwrap().login,
            LoginState::SignedIn { .. }
        ));
        let probe = &fixture.environment.probe_directory;
        // The reply proves the PID files are complete before the probe can
        // close stdin and start the bounded cleanup.
        let leader = fs::read_to_string(probe.join("leader.pid")).unwrap();
        let leader = rustix::process::Pid::from_raw(leader.trim().parse().unwrap()).unwrap();
        assert!(rustix::process::getpgid(Some(leader)).is_err());
        if waits {
            assert_child_terminated(probe).await;
        }
    }
}

#[tokio::test]
async fn times_out_a_harness_and_kills_its_children() {
    let fixture = Fixture::new();
    fixture.install("bin/claude", WAIT_FOR_CHILD);
    let environment = fixture.environment.clone();
    let probe_timeout = environment.probe_timeout;
    tokio::time::pause();
    let discovery = tokio::spawn(async move { discover(&environment).await });
    wait_for_child_pid(&fixture.environment.probe_directory).await;
    tokio::time::advance(probe_timeout).await;
    tokio::time::resume();
    let [claude, _, _] = discovery.await.unwrap().unwrap();
    assert_eq!(
        claude.preferred().unwrap().version,
        VersionState::CouldNotTell {
            reason: ProbeFailure::TimedOut
        }
    );
    assert_child_terminated(&fixture.environment.probe_directory).await;
}

#[tokio::test]
async fn cancelling_discovery_kills_the_running_group() {
    let fixture = Fixture::new();
    fixture.install("bin/claude", WAIT_FOR_CHILD);
    let environment = fixture.environment.clone();
    tokio::time::pause();
    let discovery = tokio::spawn(async move { discover(&environment).await });
    wait_for_child_pid(&fixture.environment.probe_directory).await;
    discovery.abort();
    tokio::time::resume();
    assert!(discovery.await.unwrap_err().is_cancelled());
    assert_child_terminated(&fixture.environment.probe_directory).await;
}

async fn wait_for_child_pid(directory: &Path) {
    let path = directory.join("child.pid");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !fs::read_to_string(&path).is_ok_and(|text| !text.is_empty()) {
        assert!(
            std::time::Instant::now() < deadline,
            "the stand-in did not start its child"
        );
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn kills_children_after_the_executable_exits_successfully() {
    let fixture = Fixture::new();
    fixture.install(
        "bin/claude",
        &format!(
            r#"
if [ "$*" = '--version' ]; then
    /bin/sleep 60 </dev/null >/dev/null 2>&1 &
    printf '%s\n' "$!" > child.pid
fi
{CLAUDE}
"#
        ),
    );
    let [claude, _, _] = discover(&fixture.environment).await.unwrap();
    assert_eq!(
        claude.preferred().unwrap().login,
        LoginState::SignedIn {
            kind: LoginKind::SubscriptionLogin
        }
    );
    assert_child_terminated(&fixture.environment.probe_directory).await;
}

async fn assert_child_terminated(directory: &Path) {
    let saved = fs::read_to_string(directory.join("child.pid")).unwrap();
    let pid = rustix::process::Pid::from_raw(saved.trim().parse().unwrap()).unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while rustix::process::getpgid(Some(pid)).is_ok() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("probe left its child running");
}

struct Fixture {
    root: TempDir,
    environment: Environment,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::Builder::new()
            .prefix("avcode-discovery-")
            .tempdir_in("/tmp")
            .unwrap();
        let path = root.path().canonicalize().unwrap();
        let home = path.join("home");
        let probe = path.join("probe");
        fs::create_dir(&home).unwrap();
        fs::create_dir(&probe).unwrap();
        let mut environment = Environment::macos(home, vec![path.join("bin")], probe);
        environment.system_bins = vec![path.join("system")];
        Self { root, environment }
    }

    fn install(&self, relative: &str, body: &str) -> PathBuf {
        let file = self.root.path().canonicalize().unwrap().join(relative);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
        file
    }
}
