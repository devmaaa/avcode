//! A command approval is complete only when it says what will run.

use avcode_events::{PermissionTarget, ToolCall, ToolCallId, ToolKind};

use super::tests::{facts, waiting};
use crate::permission::allow_rule::{Blocked, Shown};

fn blocked(raw: Option<&str>, target: Option<PermissionTarget>) -> Option<Blocked> {
    let mut call = ToolCall::new(ToolCallId::new("tool"), "Run command", ToolKind::Execute);
    call.raw_input = raw.map(str::to_owned);
    facts(&waiting(call, Vec::new(), target, false), None).blocked_as(Shown::Whole)
}

#[test]
fn a_working_folder_and_environment_alone_do_not_describe_a_command() {
    // The checker's case.
    let undescribed = Some(Blocked::CallUndescribed);
    assert_eq!(
        blocked(Some(r#"{"cwd":"/prepared","environmentId":"local"}"#), None),
        undescribed
    );
    assert_eq!(blocked(None, None), undescribed);
    assert_eq!(blocked(Some(r#"{"command":""}"#), None), undescribed);
    assert_eq!(blocked(Some(r#"{"command":[]}"#), None), undescribed);
    // Codex: input to a running terminal, or a kind avcode does not know.
    for kind in ["writeStdin", "humanCommand", "somethingNew"] {
        let raw = format!(r#"{{"command":"ls","cwd":"/prepared","kind":"{kind}"}}"#);
        assert_eq!(blocked(Some(&raw), None), undescribed, "{kind}");
    }
    assert_eq!(
        Blocked::CallUndescribed.words(),
        "The harness did not say exactly what will run. You can deny this request."
    );
}

#[test]
fn each_driver_shape_that_names_the_command_is_complete() {
    let command = || {
        Some(PermissionTarget::CommandLine {
            command: "ls".into(),
        })
    };
    let host = Some(PermissionTarget::NetworkHost {
        host: "example.test".into(),
    });
    for (raw, target) in [
        // Codex: a typed command, its raw input with `kind: command`, or a
        // command the target leaves out (an environment assignment).
        (
            Some(r#"{"command":"ls","cwd":"/p","kind":"command"}"#),
            command(),
        ),
        (Some(r#"{"command":"TOKEN=x ls","cwd":"/p"}"#), None),
        // Codex managed network access: the host is what is granted.
        (Some(r#"{"cwd":"/p","networkApprovalContext":{}}"#), host),
        // Claude's Bash input and ACP's spellings, and an argument list.
        (Some(r#"{"command":"ls","description":"List"}"#), None),
        (Some(r#"{"commandLine":"ls"}"#), None),
        (Some(r#"{"command_line":"ls"}"#), None),
        (Some(r#"{"CommandLine":"ls"}"#), None),
        (Some(r#"{"command":["bash","-lc","ls"]}"#), None),
        (Some(r#""ls""#), None),
        (None, command()),
    ] {
        assert_eq!(blocked(raw, target.clone()), None, "{raw:?} {target:?}");
    }
}
