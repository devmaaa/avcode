//! Prepared delegated threads for the app's script catalogue.

use std::time::Duration;

use avcode_events::{Delegate, DelegationCall, DelegationErrorCode, Harness, ToolCallId};

use super::catalogue::{message, permission_options};
use super::{Script, ScriptDelegation, ScriptDelegationMatch, ScriptTool};

pub(super) fn script(name: &str) -> Script {
    match name {
        "delegation-review" => review(),
        "delegation-refused" => launch(
            Script::new(),
            "review",
            Harness::Codex,
            "Review the replay checks",
        )
        .delegation(ScriptDelegation::Branch {
            bind: "review".into(),
            outcome: ScriptDelegationMatch::Error(DelegationErrorCode::PermissionCeiling),
            matched: vec![message("The launch was refused by the permission policy.")],
            otherwise: vec![message("The launch request received an answer.")],
        })
        .on_wake(Script::new()),
        "delegation-limit" => limit(),
        "delegation-cancel" => launch(
            Script::new(),
            "wait",
            Harness::Antigravity,
            "Check the log repair",
        )
        .delegation(ScriptDelegation::Report {
            bind: "wait".into(),
        })
        .delegation(ScriptDelegation::Submit {
            bind: "cancel".into(),
            tool: ScriptTool::CancelOf("wait".into()),
        })
        .delegation(ScriptDelegation::Report {
            bind: "cancel".into(),
        })
        .on_wake(Script::new().emit(
            Duration::ZERO,
            message("The log repair assignment was cancelled."),
        )),
        "delegation-stop" => wait().delegation(ScriptDelegation::Hold),
        "delegation-wait" | "delegation-restart" => wait(),
        _ => Script::new(),
    }
}

pub(super) fn children() -> impl Iterator<Item = (&'static str, Script)> {
    [
        (
            "delegation-review-child",
            Script::new()
                .ask_permission(
                    Duration::ZERO,
                    ToolCallId::new("review-check"),
                    permission_options(false),
                )
                .emit(
                    Duration::ZERO,
                    message("Replay review: the sequence assertion covers the failed append."),
                ),
        ),
        (
            "delegation-failed-child",
            Script::new().fail("The prepared test runner could not open the recorded session."),
        ),
        (
            "delegation-waiting-child",
            Script::new()
                .ask_permission(
                    Duration::ZERO,
                    ToolCallId::new("log-repair"),
                    permission_options(false),
                )
                .emit(Duration::ZERO, message("Log repair review complete.")),
        ),
    ]
    .into_iter()
}

fn review() -> Script {
    let script = launch(
        Script::new(),
        "review",
        Harness::Codex,
        "Review the replay checks",
    );
    launch(script, "tests", Harness::ClaudeCode, "Check the recorded-session tests")
        .delegation(ScriptDelegation::Branch {
            bind: "review".into(),
            outcome: ScriptDelegationMatch::Success,
            matched: vec![message("The replay review is running in its own thread.")],
            otherwise: vec![message("The replay review could not start.")],
        })
        .delegation(ScriptDelegation::Branch {
            bind: "tests".into(),
            outcome: ScriptDelegationMatch::Success,
            matched: vec![message("The recorded-session checks have a separate thread.")],
            otherwise: vec![message("The recorded-session checks could not start.")],
        })
        .on_wake(Script::new().emit(Duration::ZERO, message(
            "**Review the replay checks** found coverage for failed appends. \
             **Check the recorded-session tests** could not open the recording, so that part of the review is incomplete.",
        )))
}

fn wait() -> Script {
    launch(
        Script::new(),
        "wait",
        Harness::Antigravity,
        "Check the log repair",
    )
    .delegation(ScriptDelegation::Report {
        bind: "wait".into(),
    })
    .on_wake(Script::new().emit(
        Duration::ZERO,
        message("I’ve received the log repair result."),
    ))
}

fn limit() -> Script {
    let mut script = Script::new();
    for name in ["first", "second", "third"] {
        script = launch(script, name, Harness::Antigravity, "Check the log repair");
        script = script.delegation(ScriptDelegation::Branch {
            bind: name.into(),
            outcome: ScriptDelegationMatch::Error(DelegationErrorCode::LimitReached),
            matched: vec![message(
                "The harness limit kept this assignment from starting.",
            )],
            otherwise: Vec::new(),
        });
    }
    script.on_wake(Script::new())
}

fn launch(script: Script, bind: &str, harness: Harness, task: &str) -> Script {
    script.delegation(ScriptDelegation::Submit {
        bind: bind.into(),
        tool: ScriptTool::Call(DelegationCall::Delegate(Delegate {
            client_request_id: bind.into(),
            task: task.into(),
            title: Some(task.into()),
            harness: Some(harness),
            model: None,
            permission_mode: None,
        })),
    })
}
