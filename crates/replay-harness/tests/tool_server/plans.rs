//! The three harness dialects around the same test MCP client.

use std::path::Path;

use avcode_events::{DriverSpec, PermissionMode};
use serde_json::{Value, json};

pub(super) const PROMPT: &str = "Delegate a review.";
pub(super) const WAKE: &str = "avcode is delivering results from delegated threads.\n{{wake}}";

pub(super) fn plan(path: &Path, driver: &DriverSpec, body: Vec<Value>, wake: bool) -> Value {
    plan_with_mode(path, driver, PermissionMode::Ask, body, wake)
}

pub(super) fn plan_with_mode(
    path: &Path,
    driver: &DriverSpec,
    mode: PermissionMode,
    body: Vec<Value>,
    wake: bool,
) -> Value {
    let (args, mut steps) = match driver {
        DriverSpec::Claude => claude(),
        DriverSpec::Codex => codex(mode == PermissionMode::ReadOnly),
        DriverSpec::Antigravity => acp(),
        _ => panic!("replay needs a harness driver"),
    };
    let commands = match driver {
        DriverSpec::Claude => claude_turn,
        DriverSpec::Codex => codex_turn,
        DriverSpec::Antigravity => acp_turn,
        _ => unreachable!(),
    };
    steps.extend(commands(PROMPT, false, body));
    if wake {
        steps.extend(commands(WAKE, true, Vec::new()));
    }
    json!({"args":args,"env":[["HOME",path.join("home")]],"steps":steps})
}

fn claude() -> (Value, Vec<Value>) {
    let args = json!([
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--include-partial-messages",
        "--verbose",
        "--permission-prompt-tool",
        "stdio",
        "--replay-user-messages",
        "--permission-mode",
        "default",
        "--mcp-config",
        "{{mcp_config}}",
        "--allowedTools",
        "mcp__{{mcp_server}}__avcode_capabilities",
        "mcp__{{mcp_server}}__avcode_delegate",
        "mcp__{{mcp_server}}__avcode_status",
        "mcp__{{mcp_server}}__avcode_cancel",
        "--session-id",
        "{{session}}"
    ]);
    let steps = vec![
        json!({"expect_subset":{"type":"control_request","request_id":"avcode-initialize","request":{"subtype":"initialize"}}}),
        stdout(
            &json!({"type":"control_response","response":{"request_id":"avcode-initialize","subtype":"success","response":{"permissionMode":"default"}}}),
        ),
        json!({"mcp_start":"claude"}),
    ];
    (args, steps)
}

fn claude_turn(text: &str, wake: bool, body: Vec<Value>) -> Vec<Value> {
    let prompt = if wake {
        "{{wake_prompt}}"
    } else {
        "{{prompt}}"
    };
    let mut steps = vec![
        json!({"expect_subset":{"type":"user","uuid":prompt,"message":{"role":"user","content":text}}}),
        stdout(&json!({"type":"command_lifecycle","state":"started","command_uuid":prompt})),
    ];
    steps.extend(body);
    steps.push(stdout(&json!({"type":"result","subtype":"success","stop_reason":"end_turn","session_id":"{{session}}"})));
    steps
}

fn codex(read_only: bool) -> (Value, Vec<Value>) {
    let (sandbox, approval, report) = if read_only {
        (
            "read-only",
            "never",
            json!({"type":"readOnly","networkAccess":false}),
        )
    } else {
        (
            "workspace-write",
            "untrusted",
            json!({
                "type":"workspaceWrite","writableRoots":[],"networkAccess":false,
                "excludeTmpdirEnvVar":true,"excludeSlashTmp":true
            }),
        )
    };
    let steps = vec![
        json!({"expect_subset":{"id":1,"method":"initialize","params":{"clientInfo":{"name":"avcode"}}}}),
        stdout(&json!({"id":1,"result":{"userAgent":"avcode/0.171.0 (macOS; aarch64)"}})),
        json!({"expect_subset":{"method":"initialized"}}),
        json!({"expect_subset":{"id":2,"method":"thread/start","params":{
            "cwd":"{{cwd}}","sandbox":sandbox,"approvalPolicy":approval,"approvalsReviewer":"user","config":{"features.goals":false}
        }}}),
        json!({"mcp_start":"codex"}),
        stdout(
            &json!({"id":2,"result":{"thread":{"id":"codex-thread","turns":[]},"cwd":"{{cwd}}",
            "approvalPolicy":approval,"approvalsReviewer":"user","sandbox":report}}),
        ),
    ];
    (json!(["app-server"]), steps)
}

fn codex_turn(text: &str, wake: bool, body: Vec<Value>) -> Vec<Value> {
    let (id, turn, root) = if wake {
        (4, "turn-2", "{{wake_root}}")
    } else {
        (3, "turn-1", "{{root}}")
    };
    let mut params = json!({
        "threadId":"codex-thread","rootTurnId":root,"cwd":"{{cwd}}",
        "input":[{"type":"text","text":text,"text_elements":[]}]
    });
    let mut started = json!({"id":turn,"rootTurnId":root,"status":"inProgress"});
    if wake {
        params["clientUserMessageId"] = json!("{{wake_input}}");
        started["items"] =
            json!([{"type":"userMessage","id":"wake-message","clientId":"{{wake_input}}"}]);
    }
    let mut steps = vec![
        json!({"expect_subset":{"id":id,"method":"turn/start","params":params}}),
        stdout(&json!({"id":id,"result":{"turn":started}})),
    ];
    steps.extend(body);
    steps.push(stdout(&json!({"method":"turn/completed","params":{"threadId":"codex-thread","turn":{"id":turn,"status":"completed"}}})));
    steps
}

fn acp() -> (Value, Vec<Value>) {
    let steps = vec![
        json!({"expect_subset":{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientInfo":{"name":"avcode"}}}}),
        recording("acp", "initialize.ndjson"),
        json!({"expect_subset":{"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":"{{cwd}}"}}}),
        json!({"mcp_start":"acp"}),
        recording("acp", "new-session.ndjson"),
        json!({"expect_subset":{"id":3,"method":"session/set_mode","params":{"sessionId":"acp-thread","modeId":"default"}}}),
        stdout(&json!({"jsonrpc":"2.0","id":3,"result":{}})),
    ];
    (json!(["acp"]), steps)
}

fn acp_turn(text: &str, wake: bool, body: Vec<Value>) -> Vec<Value> {
    let mut steps = Vec::new();
    let id = if wake {
        steps.extend([
            json!({"expect_subset":{"id":5,"method":"session/set_mode","params":{"sessionId":"acp-thread","modeId":"default"}}}),
            stdout(&json!({"jsonrpc":"2.0","id":5,"result":{}})),
        ]);
        6
    } else {
        4
    };
    steps.push(
        json!({"expect_subset":{"id":id,"method":"session/prompt","params":{
            "sessionId":"acp-thread","prompt":[{"type":"text","text":text}]
        }}}),
    );
    steps.extend(body);
    steps.push(stdout(
        &json!({"jsonrpc":"2.0","id":id,"result":{"stopReason":"end_turn"}}),
    ));
    steps
}

pub(super) fn driver_permissions(driver: &DriverSpec) -> Vec<Value> {
    match driver {
        DriverSpec::Claude => vec![
            recording("claude", "delegation-tool-own.ndjson"),
            json!({"expect_subset":{"type":"control_response","response":{"request_id":"own","response":{"behavior":"allow"}}}}),
            recording("claude", "delegation-tool-foreign.ndjson"),
            json!({"expect_subset":{"type":"control_response","response":{"request_id":"foreign","response":{"behavior":"allow"}}}}),
        ],
        DriverSpec::Codex => vec![
            recording("codex", "delegation-tool-own.ndjson"),
            json!({"expect_subset":{"id":"own","result":{"action":"accept","content":{}}}}),
            recording("codex", "delegation-tool-user-input.ndjson"),
            json!({"expect_subset":{"id":"tool-input","result":{"answers":{"mcp_tool_call_approval_call":{"answers":["Allow"]}}}}}),
            recording("codex", "delegation-tool-foreign.ndjson"),
            json!({"expect_subset":{"id":"foreign","result":{"action":"accept","content":{}}}}),
        ],
        DriverSpec::Antigravity => vec![
            recording("acp", "delegation-tool-own.ndjson"),
            json!({"expect_subset":{"id":"own","result":{"outcome":{"outcome":"selected","optionId":"allow"}}}}),
            recording("acp", "delegation-tool-spoofed-title.ndjson"),
            json!({"expect_subset":{"id":"spoofed","result":{"outcome":{"outcome":"selected","optionId":"allow"}}}}),
            recording("acp", "delegation-tool-foreign.ndjson"),
            json!({"expect_subset":{"id":"foreign","result":{"outcome":{"outcome":"selected","optionId":"allow"}}}}),
        ],
        _ => unreachable!(),
    }
}

pub(super) fn stdout(value: &Value) -> Value {
    json!({"stdout":format!("{value}\n")})
}

fn recording(dialect: &str, file: &str) -> Value {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/tests/recorded-sessions");
    json!({"emit":base.join(dialect).join(file)})
}
