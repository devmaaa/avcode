//! What a Codex-only launch executes, with probes and a turn through the engine.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use avcode_engine::{
    ClaudeConfig, DiscoveryEnvironment, Engine, EngineConfig, EngineEvents, ProbeEnvironment, start,
};
use avcode_events::{
    Command, DiscoveryResult, DriverSpec, EngineEvent, Harness, HarnessDiscovery, HarnessSet,
    PermissionMode, Readiness, RejectionKind, RequestId, StopReason, ThreadEvent, ThreadId,
};

const PATIENCE: Duration = Duration::from_secs(20);

const LOGGER: &str = r#"
root=${AVCODE_TEST_ROOT:-${HOME%/*}}
{ printf 'EXEC %s|args=%s|cwd=%s|env=' "$0" "$*" "$PWD"; /usr/bin/env | LC_ALL=C /usr/bin/sort | /usr/bin/tr '\n' ';'; printf '\n'; } >> "$root/calls"
"#;

const SHELL: &str = r#"
printf 'shell chatter on stdout\n'
printf 'shell chatter on stderr\n' >&2
if IFS= read -r answer; then printf 'SHELL read a line from stdin\n' >> "$root/calls"; else printf 'SHELL stdin gave EOF\n' >> "$root/calls"; fi
export HTTPS_PROXY=http://proxy.example:8080
export https_proxy=http://user:secret@proxy.example:8080
export SSL_CERT_FILE="$root/ca.pem"
export OPENAI_API_KEY=shell-secret
export NODE_OPTIONS=--require=/tmp/x.js
export LANG=en_US.UTF-8
export CODEX_HOME="$root/profile with spaces"
export CLAUDE_CONFIG_DIR="$root/claude-profile"
export GEMINI_CLI_HOME="$root/gemini-profile"
exec /bin/sh -c "$4"
"#;

const CODEX: &str = r#"#!/usr/bin/perl
use strict; use warnings; use JSON::PP; use Cwd;
my $root = $ENV{AVCODE_TEST_ROOT};
my $version = '0.172.0-alpha.1+build.2';
open my $log, '>>', "$root/calls" or exit 95;
$log->autoflush(1);
my @env = map { "$_=$ENV{$_}" } sort keys %ENV;
print $log "EXEC $0|args=@ARGV|cwd=" . getcwd() . "|env=" . join(';', @env) . "\n";
if ("@ARGV" eq '--version') { print "codex-cli $version\n"; exit 0 }
if ("@ARGV" eq 'login status') { print "Logged in using ChatGPT\n"; exit 0 }
exit 90 unless "@ARGV" eq 'app-server';
$| = 1;
my $json = JSON::PP->new->canonical;
while (my $line = <STDIN>) {
  chomp $line;
  print $log "STDIN $line\n";
  my $m = eval { decode_json($line) } or next;
  my $method = $m->{method} // '';
  my $id = $m->{id};
  next unless defined $id;
  my $r;
  if ($method eq 'initialize') { $r = { userAgent => "codex_cli_rs/$version (stand-in)" } }
  elsif ($method eq 'model/list') { $r = { data => [], nextCursor => undef } }
  elsif ($method eq 'thread/start') {
    my $p = $m->{params};
    $r = { thread => { id => 'stand-in-thread', turns => [] }, cwd => $p->{cwd},
      approvalPolicy => $p->{approvalPolicy}, approvalsReviewer => $p->{approvalsReviewer},
      sandbox => { type => 'workspaceWrite', writableRoots => [], networkAccess => JSON::PP::false,
        excludeTmpdirEnvVar => JSON::PP::true, excludeSlashTmp => JSON::PP::true } };
  }
  elsif ($method eq 'turn/start') {
    print $json->encode({ id => $id, result => { turn => { id => 'turn-1',
      rootTurnId => $m->{params}{rootTurnId}, status => 'inProgress' } } }), "\n";
    print $json->encode({ method => 'turn/completed', params => { threadId => 'stand-in-thread',
      turn => { id => 'turn-1', status => 'completed' } } }), "\n";
    next;
  }
  else { print $json->encode({ id => $id, error => { code => -32601, message => 'stand-in' } }), "\n"; next }
  print $json->encode({ id => $id, result => $r }), "\n";
}
print $log "STDIN closed\n";
"#;

struct Root(tempfile::TempDir);

impl Root {
    fn path(&self) -> &Path {
        self.0.path()
    }

    fn script(&self, name: &str, body: &str) -> PathBuf {
        let path = self.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text = if body.starts_with("#!") {
            body.to_owned()
        } else {
            format!("#!/bin/sh\n{LOGGER}\n{body}\n")
        };
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        path
    }

    fn calls(&self) -> String {
        fs::read_to_string(self.path().join("calls")).unwrap_or_default()
    }
}

fn root() -> Root {
    let root = Root(tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap());
    for directory in ["bin", "home", "probe", "project", "data"] {
        fs::create_dir(root.path().join(directory)).unwrap();
    }
    root
}

fn probes(root: &Root) -> ProbeEnvironment {
    let base = root.path();
    let mut probes = ProbeEnvironment::macos(
        base.join("home"),
        vec![base.join("bin")],
        base.join("probe"),
    );
    probes.system_bins = Vec::new();
    // What inherited_variables() would pass, plus names the launch must drop.
    probes.variables = vec![
        ("AVCODE_TEST_ROOT".into(), base.as_os_str().to_owned()),
        ("USER".into(), "person".into()),
        ("TERM".into(), "xterm-256color".into()),
        ("CLAUDE_CODE_USE_BEDROCK".into(), "1".into()),
        ("CLAUDE_CODE_USE_VERTEX".into(), "1".into()),
        ("ANTHROPIC_VERTEX_PROJECT_ID".into(), "stand-in".into()),
        ("AWS_REGION".into(), "stand-in".into()),
        ("AWS_CA_BUNDLE".into(), base.join("aws-ca").into_os_string()),
        ("ALL_PROXY".into(), "http://user:pw@proxy.example:1".into()),
        ("CLAUDECODE".into(), "1".into()),
        ("CODEX_THREAD_ID".into(), "outer".into()),
        (
            "CODEX_INTERNAL_ORIGINATOR_OVERRIDE".into(),
            "someone-else".into(),
        ),
    ];
    probes.probe_timeout = PATIENCE;
    probes
}

async fn next(events: &mut EngineEvents) -> EngineEvent {
    tokio::time::timeout(PATIENCE, async {
        loop {
            let event = events.recv().await.expect("engine running");
            if !matches!(
                event,
                EngineEvent::ThreadSummaryChanged { .. }
                    | EngineEvent::HarnessCatalogueChanged { .. }
                    | EngineEvent::CommandCompleted { .. }
            ) {
                break event;
            }
        }
    })
    .await
    .expect("an engine event in time")
}

async fn completed(events: &mut EngineEvents) -> Vec<HarnessDiscovery> {
    loop {
        if let EngineEvent::DiscoveryFinished { result } = next(events).await {
            let DiscoveryResult::Completed { harnesses, warning } = result else {
                panic!("discovery did not complete: {result:?}");
            };
            assert_eq!(warning, None);
            return harnesses;
        }
    }
}

fn start_thread(driver: DriverSpec, folder: &Path, request: u64) -> Command {
    Command::StartThread {
        choice: Default::default(),
        initial_prompt: None,
        request: RequestId(request),
        driver,
        parent: None,
        working_directory: folder.to_str().map(str::to_owned),
        permission_mode: PermissionMode::default(),
    }
}

async fn save_claude_thread(base: &Path, database: &Path) -> ThreadId {
    let config = EngineConfig::default()
        .database_path(database)
        .claude(ClaudeConfig::new(base.join("pinned/claude")));
    let (engine, mut events) = start(config).unwrap();
    engine
        .send(start_thread(DriverSpec::Claude, &base.join("project"), 1))
        .unwrap();
    let EngineEvent::ThreadStarted { thread, .. } = next(&mut events).await else {
        panic!("expected the saved Claude thread");
    };
    thread.id
}

#[tokio::test]
async fn codex_only_launch_uses_the_shell_profile_and_executes_only_codex() {
    let root = root();
    let base = root.path();
    let database = base.join("data/threads.sqlite3");
    for name in [
        "bin/claude",
        "bin/agy",
        "home/.local/bin/claude",
        "home/.local/bin/agy",
        "home/.claude/local/claude",
        "home/.gemini/bin/agy",
        "home/.antigravity/antigravity/bin/agy",
        "pinned/claude",
        "pinned/agy",
    ] {
        root.script(name, "exit 91");
    }
    root.script("bin/codex", CODEX);
    let shell = root.script("test-shell", SHELL);
    let launchctl = root.script("test-launchctl", "exit 1");
    fs::write(base.join("ca.pem"), "stand-in").unwrap();

    let saved_claude = save_claude_thread(base, &database).await;
    assert_eq!(root.calls(), "", "saving a Claude thread started a process");

    let inputs = DiscoveryEnvironment::new(probes(&root))
        .checking(HarnessSet::CODEX_ONLY)
        .with_login_shell(shell, Duration::from_secs(2))
        .with_launchctl(launchctl, Duration::from_secs(2))
        .with_pin(Harness::ClaudeCode, base.join("pinned/claude"))
        .with_pin(Harness::Antigravity, base.join("pinned/agy"));
    let (engine, mut events) = start(
        EngineConfig::default()
            .database_path(&database)
            .discovery(inputs),
    )
    .unwrap();
    let harnesses = completed(&mut events).await;
    assert_eq!(harnesses[0].readiness(), &Readiness::NotChecked);
    assert_eq!(harnesses[1].readiness(), &Readiness::Ready);
    assert_eq!(harnesses[2].readiness(), &Readiness::NotChecked);

    engine
        .send(Command::SetHarnessPin {
            harness: Harness::ClaudeCode,
            executable: Some(base.join("bin/claude")),
        })
        .unwrap();
    engine.send(Command::DiscoverHarnesses).unwrap();
    assert_eq!(completed(&mut events).await, harnesses);

    let project = base.join("project");
    for (request, command) in [
        (10, start_thread(DriverSpec::Claude, &project, 10)),
        (11, start_thread(DriverSpec::Antigravity, &project, 11)),
        (
            12,
            Command::SendPrompt {
                request: Some(RequestId(12)),
                thread: saved_claude,
                text: "Hello saved Claude".into(),
            },
        ),
    ] {
        engine.send(command).unwrap();
        let EngineEvent::CommandRejected {
            request: Some(actual),
            kind: RejectionKind::HarnessNotReady,
            reason,
            ..
        } = next(&mut events).await
        else {
            panic!("expected a refusal for command {request}");
        };
        assert_eq!(actual, RequestId(request));
        assert!(reason.contains("was not included"), "{reason}");
    }

    run_codex_turn(&engine, &mut events, &project).await;
    let calls = root.calls();
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(calls, root.calls(), "something started while idle");
    assert_calls(base, &calls);
}

async fn run_codex_turn(engine: &Engine, events: &mut EngineEvents, project: &Path) {
    engine
        .send(start_thread(DriverSpec::Codex, project, 20))
        .unwrap();
    let EngineEvent::ThreadStarted {
        request: Some(RequestId(20)),
        thread,
    } = next(events).await
    else {
        panic!("expected a Codex thread");
    };
    engine
        .send(Command::SendPrompt {
            request: Some(RequestId(21)),
            thread: thread.id.clone(),
            text: "Hello Codex".into(),
        })
        .unwrap();
    tokio::time::timeout(PATIENCE, async {
        loop {
            if let EngineEvent::Thread {
                thread: source,
                entry,
            } = next(events).await
                && source == thread.id
                && let ThreadEvent::TurnEnd { reason, detail, .. } = entry.event
            {
                assert_eq!(reason, StopReason::Completed, "{detail:?}");
                break;
            }
        }
    })
    .await
    .unwrap();
}

fn assert_calls(base: &Path, calls: &str) {
    let executions: Vec<_> = calls
        .lines()
        .filter_map(|line| line.strip_prefix("EXEC "))
        .collect();
    let expected = [
        ("test-shell", None),
        ("bin/codex", Some("--version")),
        ("bin/codex", Some("login status")),
        ("test-shell", None),
        ("bin/codex", Some("--version")),
        ("bin/codex", Some("login status")),
        ("bin/codex", Some("app-server")),
    ];
    assert_eq!(executions.len(), expected.len(), "{calls}");
    for (call, (launcher, args)) in executions.into_iter().zip(expected) {
        let (path, parameters) = call.split_once("|args=").unwrap();
        assert_eq!(Path::new(path), base.join(launcher), "{call}");
        if let Some(args) = args {
            assert_codex_environment(base, parameters, args);
        }
    }
    assert_eq!(calls.matches("SHELL stdin gave EOF").count(), 2);
    let messages: Vec<serde_json::Value> = calls
        .lines()
        .filter_map(|line| line.strip_prefix("STDIN "))
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let methods: Vec<_> = messages
        .iter()
        .map(|message| message["method"].as_str().unwrap())
        .collect();
    assert_eq!(
        methods,
        [
            "initialize",
            "initialized",
            "model/list",
            "thread/start",
            "turn/start"
        ]
    );
    assert_eq!(messages[0]["params"]["clientInfo"]["name"], "avcode");
    assert_eq!(messages[4]["params"]["input"][0]["text"], "Hello Codex");
}

fn assert_codex_environment(base: &Path, call: &str, args: &str) {
    let (actual, parameters) = call.split_once("|cwd=").unwrap();
    assert_eq!(actual, args);
    let (folder, environment) = parameters.split_once("|env=").unwrap();
    let expected = if args == "app-server" {
        "project"
    } else {
        "probe"
    };
    assert_eq!(Path::new(folder), base.join(expected));
    for entry in [
        format!("CODEX_HOME={}/profile with spaces", base.display()),
        format!("SSL_CERT_FILE={}/ca.pem", base.display()),
        "HTTPS_PROXY=http://proxy.example:8080".into(),
    ] {
        assert!(
            environment.split(';').any(|setting| setting == entry),
            "{call}"
        );
    }
    for setting in environment.split(';') {
        let (name, _) = setting.split_once('=').unwrap();
        assert!(
            ![
                "CLAUDE",
                "GEMINI",
                "ANTHROPIC_",
                "AWS_",
                "NODE_OPTIONS",
                "OPENAI_API_KEY",
                "ALL_PROXY",
                "https_proxy",
                "CODEX_THREAD_ID",
                "CODEX_INTERNAL_ORIGINATOR_OVERRIDE",
            ]
            .iter()
            .any(|prefix| name.starts_with(prefix)),
            "{setting}"
        );
    }
}
