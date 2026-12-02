//! The staged Codex diagnostic is exercised only with the replay harness.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs::{self, DirBuilder, File};
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _, symlink};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use avcode_engine::codex_diagnostic::{Diagnostic, OneTurn, Stage};
use serde_json::{Value, json};

#[path = "codex_diagnostic/releases.rs"]
mod releases;

const PROMPT: &str = "synthetic prompt example: reply only OK";
const PRIVATE: &str = "do-not-record-secret-sample";
const SESSION: &str = "private-harness-session";
const ARGS: &[&str] = &[
    "-c",
    "features.goals=false",
    "-c",
    "features.memories=false",
    "-c",
    "features.multi_agent=false",
    "-c",
    "features.multi_agent_v2=false",
    "-c",
    "features.hooks=false",
    "-c",
    "features.plugins=false",
    "-c",
    "features.apps=false",
    "-c",
    "features.shell_tool=false",
    "-c",
    "web_search=\"disabled\"",
    "-c",
    "analytics.enabled=false",
    "-c",
    "model_provider=\"openai\"",
    "app-server",
];

struct Replay {
    request: Diagnostic,
    _root: tempfile::TempDir,
}

impl Replay {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        // Other workspace builds may replace Cargo's binary between stages.
        let executable = root.path().join("replay-stand-in");
        fs::copy(env!("CARGO_BIN_EXE_avcode-replay-harness"), &executable).unwrap();
        let request = Diagnostic {
            executable,
            data_dir: root.path().join("diagnostic"),
            codex_home: root.path().join("profile"),
            required_version: None,
        };
        DirBuilder::new()
            .mode(0o700)
            .create(&request.codex_home)
            .unwrap();
        Self {
            request,
            _root: root,
        }
    }

    fn checked() -> Self {
        let replay = Self::new();
        replay.request.run(Stage::Describe).unwrap();
        replay.request.run(Stage::Check).unwrap();
        replay
    }

    fn handshaken() -> Self {
        let replay = Self::checked();
        let mut steps = replay.initialize("avcode/0.171.0 (prepared)");
        steps.push(frame(
            &json!({"method":"item/future-notification","params":{PRIVATE:PRIVATE,"text":PRIVATE}}),
        ));
        steps.push(json!({"stdout":"invalid-json containing do-not-record-secret-sample\n"}));
        replay.prepare_handshake("codex-cli 0.171.0", "Logged in using ChatGPT", 0, &steps);
        replay.request.run(Stage::Handshake).unwrap();
        replay
    }

    fn work(&self) -> PathBuf {
        self.request.data_dir.canonicalize().unwrap().join("work")
    }

    fn initialize(&self, user_agent: &str) -> Vec<Value> {
        vec![
            expect(
                1,
                "initialize",
                &json!({
                    "clientInfo":{"name":"avcode","title":"avcode","version":env!("CARGO_PKG_VERSION")},
                    "capabilities":{"optOutNotificationMethods":["turn/diff/updated"]}
                }),
            ),
            frame(&json!({"id":1, "result":{
                "userAgent":user_agent,
                "codexHome":self.request.codex_home.canonicalize().unwrap(),
                "accountEmail":PRIVATE
            }})),
            json!({"expect":{"method":"initialized"}}),
        ]
    }

    fn plan(&self, args: &[&str], steps: &[Value]) -> Value {
        let root = self.request.data_dir.canonicalize().unwrap();
        json!({
            "args":args,
            "env":[["PATH","/usr/bin:/bin"], ["LANG","C"],
                ["HOME",root.join("home")], ["TMPDIR",root.join("tmp")],
                ["CODEX_HOME",self.request.codex_home.canonicalize().unwrap()]],
            "env_absent":["RUST_LOG", "CODEX_THREAD_ID", "CODEX_INTERNAL_ORIGINATOR_OVERRIDE", "OPENAI_API_KEY"],
            "steps":steps
        })
    }

    fn write_plan(&self, plan: &Value) {
        fs::write(self.work().join("replay.json"), plan.to_string()).unwrap();
    }

    fn prepare_handshake(&self, version: &str, login: &str, code: u8, steps: &[Value]) {
        self.prepare_version(
            json!({"stdout":format!("{version}\n")}),
            &self.login_plan(login, code, steps),
        );
    }

    fn prepare_version(&self, output: Value, next: &Value) {
        self.write_plan(&self.plan(&["--version"], &[output, json!({"replace_plan":next})]));
    }

    fn login_plan(&self, login: &str, code: u8, steps: &[Value]) -> Value {
        self.plan(
            &["login", "status"],
            &[
                json!({"stderr":format!("{login}\n")}),
                json!({"replace_plan":self.plan(ARGS, steps)}),
                json!({"exit":code}),
            ],
        )
    }

    fn prepare_turn(&self, steps: &[Value]) {
        self.prepare_handshake(
            "codex-cli 0.171.0",
            "Logged in using an API key - secret08***r3d4c",
            0,
            steps,
        );
    }

    fn open(&self, permission: &Value) -> Vec<Value> {
        let mut steps = self.initialize("avcode/0.171.0");
        steps.extend([
            expect(2, "model/list", &json!({"includeHidden":false})),
            frame(&json!({"id":2, "result":{"data":[{
                "id":"synthetic","supportedReasoningEfforts":[{"reasoningEffort":"low"}]
            }], "nextCursor":"opaque-private-cursor"}})),
            expect(
                3,
                "thread/start",
                &json!({
                    "cwd":self.work(), "sandbox":"read-only", "approvalPolicy":"never",
                    "approvalsReviewer":"user", "model":"synthetic", "modelProvider":"openai",
                    "config":{"features.goals":false}
                }),
            ),
            frame(&json!({"id":3,"result":permission})),
        ]);
        steps
    }

    fn permission(&self) -> Value {
        json!({
            "thread":{"id":SESSION,"turns":[]}, "cwd":self.work(),
            "approvalPolicy":"never","approvalsReviewer":"user",
            "sandbox":{"type":"readOnly","networkAccess":false},
            "instructionSources":[], "model":"synthetic", "modelProvider":"openai", "serviceTier":null
        })
    }

    fn expect_turn(&self) -> Value {
        expect(
            4,
            "turn/start",
            &json!({
                "threadId":SESSION, "rootTurnId":"{{root}}",
                "cwd":self.work(), "input":[{"type":"text","text":PROMPT,"text_elements":[]}],
                "sandboxPolicy":{"type":"readOnly","networkAccess":false},
                "approvalPolicy":"never", "approvalsReviewer":"user", "model":"synthetic", "effort":"low"
            }),
        )
    }

    fn trace(&self, name: &str) -> (String, Vec<Value>) {
        let text = fs::read_to_string(self.request.data_dir.join(name)).unwrap();
        let lines: Vec<Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert!(lines.windows(2).all(|lines| {
            lines[0]["elapsed_us"].as_u64().unwrap() <= lines[1]["elapsed_us"].as_u64().unwrap()
        }));
        (text, lines)
    }

    fn record(&self) -> Value {
        serde_json::from_slice(&fs::read(self.request.data_dir.join("stages.json")).unwrap())
            .unwrap()
    }

    fn receipts(&self) -> Value {
        self.record()["turns"].clone()
    }
}

fn turn(acknowledge_uncertain: bool, seconds: u64) -> Stage {
    Stage::OneTurn(OneTurn {
        deadline: Duration::from_secs(seconds),
        acknowledge_uncertain,
        prompt: PROMPT.into(),
        model: "synthetic".into(),
        reasoning_level: "low".into(),
    })
}

fn expect(id: u64, method: &str, params: &Value) -> Value {
    json!({"expect":{"id":id,"method":method,"params":params}})
}

fn frame(value: &Value) -> Value {
    json!({"stdout":format!("{value}\n")})
}

fn started() -> Value {
    frame(
        &json!({"method":"turn/started","params":{"threadId":SESSION, "turn":{"id":"{{root}}","status":"inProgress"}}}),
    )
}

fn delta() -> Value {
    frame(
        &json!({"method":"item/agentMessage/delta","params":{"threadId":SESSION,"turnId":"{{root}}","itemId":PRIVATE,"delta":"OK"}}),
    )
}

fn complete() -> Value {
    frame(
        &json!({"method":"turn/completed","params":{"threadId":SESSION, "turn":{"id":"{{root}}","status":"completed"}}}),
    )
}

fn receipt(root: &str) -> Value {
    frame(&json!({"id":4,"result":{"turn":{"id":root}}}))
}

fn methods(lines: &[Value]) -> Vec<&str> {
    lines
        .iter()
        .filter(|line| line["direction"] == "out_attempt")
        .filter_map(|line| line["frame"]["method"].as_str())
        .collect()
}

#[test]
fn a_later_stage_requires_the_saved_pass() {
    let replay = Replay::new();
    assert_eq!(
        replay.request.run(Stage::Check).unwrap_err().to_string(),
        "A required diagnostic path or record is missing."
    );
    assert!(!replay.request.data_dir.exists());
    let describe = replay.request.run(Stage::Describe).unwrap();
    assert!(describe.contains("explicit absolute path") && describe.contains("names withheld"));
    assert!(describe.contains("any Codex release supported by avcode"));
    assert!(!replay.work().join("replay.json").exists());
    assert_eq!(
        replay
            .request
            .run(Stage::Handshake)
            .unwrap_err()
            .to_string(),
        "Run the check stage before handshake."
    );
    replay.request.run(Stage::Check).unwrap();
    assert_eq!(
        replay.request.run(turn(false, 4)).unwrap_err().to_string(),
        "Run a passing handshake before one-turn."
    );
    assert!(!replay.request.data_dir.join("handshake.ndjson").exists());
    assert!(!replay.request.data_dir.join("turn-1.ndjson").exists());
    assert_eq!(replay.record()["version"], Value::Null);
}

#[test]
fn symlink_target_is_pinned_and_scripts_cannot_pass_check() {
    let mut replay = Replay::new();
    let link = replay._root.path().join("explicit-launcher");
    symlink(&replay.request.executable, &link).unwrap();
    let native = replay.request.executable.clone();
    replay.request.executable.clone_from(&link);
    replay.request.run(Stage::Describe).unwrap();
    replay.request.run(Stage::Check).unwrap();
    let other = replay._root.path().join("replacement");
    fs::copy(native, &other).unwrap();
    fs::remove_file(&link).unwrap();
    symlink(other, &link).unwrap();
    assert!(
        replay
            .request
            .run(Stage::Handshake)
            .unwrap_err()
            .to_string()
            .contains("different binary")
    );

    let mut replay = Replay::new();
    replay.request.executable = replay._root.path().join("wrapper");
    fs::write(&replay.request.executable, "#!/bin/sh\ntouch did-run\n").unwrap();
    fs::set_permissions(
        &replay.request.executable,
        fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    replay.request.run(Stage::Describe).unwrap();
    let refusal = replay.request.run(Stage::Check).unwrap_err().to_string();
    assert!(
        refusal.contains("shims"),
        "refused for another reason: {refusal}"
    );
    assert!(!replay.work().join("did-run").exists());
}

#[test]
fn handshake_allows_only_initialize_and_saves_no_private_values() {
    let replay = Replay::handshaken();
    let (text, lines) = replay.trace("handshake.ndjson");
    assert_eq!(methods(&lines), ["initialize", "initialized"]);
    assert!(
        lines
            .iter()
            .any(|line| line["event"] == "ignored_malformed_frame")
    );
    assert!(
        lines
            .iter()
            .any(|line| line["event"] == "server_exit" && line["code"] == 0)
    );
    assert!(!text.contains(PRIVATE));
    assert!(!text.contains(replay.request.codex_home.to_str().unwrap()));
    assert_eq!(
        fs::metadata(replay.request.data_dir.join("handshake.ndjson"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}

#[test]
fn wrong_release_identity_or_home_never_passes_handshake() {
    for (version, agent, wrong_home) in [
        ("codex-cli 0.172.0", "avcode/0.171.0", false),
        ("codex-cli 0.171.0", "avcode/0.172.0", false),
        ("codex-cli 0.171.0", "codex-cli/0.171.0", false),
        ("codex-cli 0.171.0", "avcode/0.171.0", true),
    ] {
        let replay = Replay::checked();
        let mut startup = replay.initialize(agent);
        if wrong_home {
            startup[1] = frame(&json!({"id":1,"result":{"userAgent":agent,"codexHome":"/other"}}));
        }
        replay.prepare_handshake(version, "Logged in using ChatGPT", 0, &startup);
        assert!(replay.request.run(Stage::Handshake).is_err());
        assert!(replay.request.run(turn(false, 4)).is_err());
        let (_, lines) = replay.trace("handshake.ndjson");
        assert!(!methods(&lines).contains(&"initialized"));
    }
}

#[test]
fn signed_out_or_unknown_login_refuses_app_server_and_never_records_key_fragments() {
    for (status, code, message) in [
        ("Not logged in", 1, "signed out"),
        ("Not logged in", 0, "unambiguous"),
        (
            "Logged in using Amazon Bedrock AWS access keys",
            0,
            "unambiguous",
        ),
        (PRIVATE, 0, "unambiguous"),
    ] {
        let replay = Replay::checked();
        replay.prepare_handshake(
            "codex-cli 0.171.0",
            status,
            code,
            &replay.initialize("avcode/0.171.0"),
        );
        let error = replay
            .request
            .run(Stage::Handshake)
            .unwrap_err()
            .to_string();
        assert!(error.contains(message), "{error}");
        let (text, lines) = replay.trace("handshake.ndjson");
        assert!(methods(&lines).is_empty());
        assert!(!text.contains(PRIVATE));
    }
}

#[test]
fn one_start_preserves_wire_order_and_accepts_a_matching_reply_after_visible_work() {
    let replay = Replay::handshaken();
    let mut steps = replay.open(&replay.permission());
    steps.extend([
        replay.expect_turn(),
        started(),
        delta(),
        complete(),
        receipt("{{root}}"),
    ]);
    replay.prepare_turn(&steps);
    assert!(
        replay
            .request
            .run(turn(false, 7))
            .unwrap()
            .contains("Answer: 2 bytes")
    );
    assert_eq!(replay.receipts(), json!(["completed"]));
    let (text, lines) = replay.trace("turn-1.ndjson");
    assert_eq!(
        methods(&lines),
        [
            "initialize",
            "initialized",
            "model/list",
            "thread/start",
            "turn/start"
        ]
    );
    for private in [
        PROMPT,
        PRIVATE,
        SESSION,
        "secret08",
        "r3d4c",
        "opaque-private-cursor",
    ] {
        assert!(!text.contains(private), "{private}");
    }
    let start = lines
        .iter()
        .find(|line| line["frame"]["method"] == "turn/start")
        .unwrap();
    let complete = lines
        .iter()
        .position(|line| line["frame"]["method"] == "turn/completed")
        .unwrap();
    let confirmed = lines
        .iter()
        .position(|line| line["event"] == "admission_confirmed")
        .unwrap();
    assert_eq!(
        start["frame"]["params"]["rootTurnId"],
        lines[complete]["frame"]["params"]["turn"]["id"]
    );
    assert_eq!(
        start["frame"]["params"]["input"][0]["text"]["redacted_bytes"],
        PROMPT.len()
    );
    assert!(complete < confirmed);
    assert!(replay.request.run(turn(false, 7)).is_err());
    assert!(!replay.request.data_dir.join("turn-2.ndjson").exists());
}

#[test]
fn mismatch_or_lost_reply_is_saved_uncertain_and_never_resends_by_itself() {
    for mismatched in [true, false] {
        let replay = Replay::handshaken();
        let mut steps = replay.open(&replay.permission());
        steps.extend([replay.expect_turn(), started(), delta(), complete()]);
        steps.push(if mismatched {
            receipt("an-older-root")
        } else {
            json!({"exit":0})
        });
        replay.prepare_turn(&steps);
        assert!(
            replay
                .request
                .run(turn(false, 7))
                .unwrap_err()
                .to_string()
                .contains("uncertain")
        );
        assert_eq!(replay.receipts(), json!(["uncertain"]));
        let (_, lines) = replay.trace("turn-1.ndjson");
        assert_eq!(
            methods(&lines)
                .iter()
                .filter(|method| **method == "turn/start")
                .count(),
            1
        );
        assert!(
            !lines
                .iter()
                .any(|line| line["event"] == "admission_confirmed")
        );
        let error = replay.request.run(turn(false, 7)).unwrap_err().to_string();
        assert!(error.contains("--acknowledge-uncertain"), "{error}");
        assert!(!replay.request.data_dir.join("turn-2.ndjson").exists());

        let mut authorized = replay.open(&replay.permission());
        authorized.extend([
            replay.expect_turn(),
            receipt("{{root}}"),
            started(),
            delta(),
            complete(),
        ]);
        replay.prepare_turn(&authorized);
        replay.request.run(turn(true, 7)).unwrap();
        assert_eq!(replay.receipts(), json!(["uncertain", "completed"]));
    }
}

#[test]
fn unexpected_permission_report_refuses_before_model_start() {
    for early_settings in [false, true] {
        let replay = Replay::handshaken();
        let mut permission = replay.permission();
        let steps = if early_settings {
            let mut steps = replay.open(&permission);
            let mut settings = permission;
            settings["sandboxPolicy"] = json!({"type":"readOnly","networkAccess":true});
            steps.insert(6, frame(&json!({"method":"thread/settings/updated","params":{"threadId":SESSION,"threadSettings":settings}})));
            steps
        } else {
            permission["sandbox"]["networkAccess"] = json!(true);
            replay.open(&permission)
        };
        replay.prepare_turn(&steps);
        let error = replay.request.run(turn(false, 7)).unwrap_err().to_string();
        assert!(
            error.contains("permissions") || error.contains("Read only"),
            "{error}"
        );
        let (_, lines) = replay.trace("turn-1.ndjson");
        assert!(!methods(&lines).contains(&"turn/start"));
        assert_eq!(replay.receipts(), json!([]));
    }
}

#[test]
fn hard_deadline_kills_a_descendant_that_ignores_term() {
    let replay = Replay::handshaken();
    let lock = replay.work().join("descendant.lock");
    let mut steps = replay.open(&replay.permission());
    steps.extend([
        replay.expect_turn(),
        json!({"spawn_descendant":{"path":lock,"ignore_term":true}}),
        json!({"wait_file":"never-release-the-stand-in"}),
    ]);
    replay.prepare_turn(&steps);
    let start = Instant::now();
    assert!(
        replay
            .request
            .run(turn(false, 3))
            .unwrap_err()
            .to_string()
            .contains("uncertain")
    );
    assert!(start.elapsed() < Duration::from_secs(6));
    assert_eq!(replay.receipts(), json!(["uncertain"]));
    let (_, lines) = replay.trace("turn-1.ndjson");
    assert!(
        lines
            .iter()
            .any(|line| line["event"] == "server_exit" && line["deadline"] == true)
    );
    let lock = File::open(lock).unwrap();
    let deadline = Instant::now() + Duration::from_secs(1);
    while lock.try_lock().is_err() {
        assert!(
            Instant::now() < deadline,
            "the replay descendant still holds its lock"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn oversized_capture_stops_and_never_grows_past_its_limit() {
    let replay = Replay::checked();
    let mut startup = replay.initialize("avcode/0.171.0");
    startup.push(json!({"repeat":{"text":"{\"method\":\"future/unknown\",\"params\":{\"token\":\"do-not-record-secret-sample\"}}\n","count":16000}}));
    replay.prepare_handshake("codex-cli 0.171.0", "Logged in using ChatGPT", 0, &startup);
    assert!(
        replay
            .request
            .run(Stage::Handshake)
            .unwrap_err()
            .to_string()
            .contains("trace")
    );
    let (text, lines) = replay.trace("handshake.ndjson");
    assert!(text.len() <= 512 * 1024);
    assert!(lines.iter().any(|line| line["event"] == "trace_limit"));
    assert!(!text.contains(PRIVATE));
}

#[test]
fn a_broken_pipe_before_the_newline_still_holds_the_receipt() {
    let replay = Replay::handshaken();
    let mut steps = replay.open(&replay.permission());
    steps.extend([
        json!({"close_input":null}),
        json!({"wait_file":"never-reopen-the-pipe"}),
    ]);
    replay.prepare_turn(&steps);
    assert!(
        replay
            .request
            .run(turn(false, 7))
            .unwrap_err()
            .to_string()
            .contains("uncertain")
    );
    let (_, lines) = replay.trace("turn-1.ndjson");
    assert_eq!(methods(&lines).last(), Some(&"turn/start"));
    assert!(
        !lines
            .iter()
            .any(|line| line["event"] == "write_complete" && line["model_start"] == true)
    );
    assert_eq!(replay.receipts(), json!(["uncertain"]));
}

#[test]
fn an_admitted_turn_with_a_lost_terminal_stays_accepted_and_cannot_repeat() {
    let replay = Replay::handshaken();
    let mut steps = replay.open(&replay.permission());
    steps.extend([
        replay.expect_turn(),
        receipt("{{root}}"),
        started(),
        json!({"exit":0}),
    ]);
    replay.prepare_turn(&steps);
    assert!(replay.request.run(turn(false, 7)).is_err());
    assert_eq!(replay.receipts(), json!(["accepted"]));
    assert!(replay.request.run(turn(true, 7)).is_err());
    assert!(!replay.request.data_dir.join("turn-2.ndjson").exists());
}

#[test]
fn a_failed_model_choice_or_required_callback_cannot_make_a_second_write() {
    for callback in [false, true] {
        let replay = Replay::handshaken();
        let mut steps = replay.open(&replay.permission());
        steps.push(replay.expect_turn());
        steps.push(if callback {
            frame(&json!({"id":PRIVATE,"method":"future/server/request","params":{"token":PRIVATE}}))
        } else {
            frame(&json!({"id":4,"error":{"code":-32602,"message":"invalid model override","data":{"token":PRIVATE}}}))
        });
        replay.prepare_turn(&steps);
        assert!(
            replay
                .request
                .run(turn(false, 7))
                .unwrap_err()
                .to_string()
                .contains("uncertain")
        );
        let (text, lines) = replay.trace("turn-1.ndjson");
        assert_eq!(
            methods(&lines),
            [
                "initialize",
                "initialized",
                "model/list",
                "thread/start",
                "turn/start"
            ]
        );
        assert!(!text.contains(PRIVATE));
    }
}

#[test]
fn shutdown_drains_owned_terminal_tail_and_preserves_only_safe_usage_numbers() {
    let replay = Replay::handshaken();
    let mut steps = replay.open(&replay.permission());
    steps.extend([
        replay.expect_turn(),
        started(),
        receipt("{{root}}"),
        complete(),
        frame(
            &json!({"method":"item/completed","params":{"threadId":SESSION,"turnId":"{{root}}",
            "item":{"id":"answer","type":"agentMessage","text":"OK"}}}),
        ),
        frame(&json!({"method":"thread/tokenUsage/updated","params":{
        "threadId":SESSION, "turnId":"{{root}}", "tokenUsage":{"last":{
            "inputTokens":12,"outputTokens":2,"cachedInputTokens":4,"reasoningOutputTokens":1,
            "sensitive":PRIVATE
        }}}})),
    ]);
    replay.prepare_turn(&steps);
    assert!(
        replay
            .request
            .run(turn(false, 7))
            .unwrap()
            .contains("Answer: 2 bytes")
    );
    let (text, lines) = replay.trace("turn-1.ndjson");
    assert!(!text.contains(PRIVATE));
    assert!(
        lines
            .iter()
            .any(|line| line["frame"]["usage"]["last"]["cachedInputTokens"] == 4)
    );
}

#[test]
fn a_working_folder_with_project_instructions_refuses_before_execution() {
    let replay = Replay::checked();
    fs::write(replay.work().join("AGENTS.md"), PRIVATE).unwrap();
    let error = replay
        .request
        .run(Stage::Handshake)
        .unwrap_err()
        .to_string();
    assert!(error.contains("outside projects"), "{error}");
    let (text, lines) = replay.trace("handshake.ndjson");
    assert!(!text.contains(PRIVATE));
    assert!(!lines.iter().any(|line| line["event"] == "probe_start"));
}
