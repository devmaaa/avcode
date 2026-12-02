use std::time::Duration;

use avcode_events::{
    NativeSubagentItem, SubagentStatus, ThreadEvent, ToolCall, ToolCallContent, ToolCallId,
    ToolCallUpdate, ToolKind, ToolStatus,
};

use crate::driver::PermissionDetails;

use super::catalogue::{message, permission_options};
use super::{Script, ScriptStep};

const BEAT: Duration = Duration::from_millis(130);
const TESTS: &str = "review-tests";
const BUILD: &str = "review-build";

pub(super) fn script() -> Script {
    let read = ToolCallId::new("read-tests");
    let command = ToolCallId::new("run-build-check");
    let mut script = start_review()
        .emit(BEAT, status(TESTS, "Review tests", SubagentStatus::Running))
        .emit(
            BEAT,
            child(
                TESTS,
                NativeSubagentItem::ThoughtChunk {
                    text: "Look for uncovered replay paths.".into(),
                },
            ),
        )
        .emit(
            BEAT,
            child(
                TESTS,
                NativeSubagentItem::ToolCall(ToolCall::new(
                    read.clone(),
                    "Read replay tests",
                    ToolKind::Read,
                )),
            ),
        )
        .emit(
            BEAT,
            status(BUILD, "Check the build", SubagentStatus::Running),
        )
        .emit(
            BEAT,
            child(
                BUILD,
                NativeSubagentItem::MessageChunk {
                    text: "The build check needs a shell command.".into(),
                },
            ),
        )
        .emit(BEAT, message("I’ve checked the configuration."))
        .emit(
            BEAT,
            child(
                TESTS,
                NativeSubagentItem::ToolCallUpdate(
                    ToolCallUpdate::new(read).status(ToolStatus::Completed),
                ),
            ),
        )
        .emit(
            BEAT,
            child(
                TESTS,
                NativeSubagentItem::MessageChunk {
                    text: "The replay tests cover the error paths.".into(),
                },
            ),
        )
        .emit(
            BEAT,
            status(TESTS, "Review tests", SubagentStatus::Completed),
        )
        .emit(
            BEAT,
            child(
                BUILD,
                NativeSubagentItem::ToolCall(ToolCall::new(
                    command.clone(),
                    "Run the build check",
                    ToolKind::Execute,
                )),
            ),
        );
    script.steps.push(request_build_check(command));
    script
        .emit(
            BEAT,
            status(BUILD, "Check the build", SubagentStatus::Failed),
        )
        .emit(
            BEAT,
            message("The replay coverage is in place. The build check could not finish."),
        )
}

fn start_review() -> Script {
    Script::new()
        .emit(BEAT, message("I’ll review the tests and build settings."))
        .emit(BEAT, launch(TESTS, "Review tests"))
        .emit(BEAT, status(TESTS, "Review tests", SubagentStatus::Started))
        .emit(BEAT, launch(BUILD, "Check the build"))
        .emit(
            BEAT,
            status(BUILD, "Check the build", SubagentStatus::Started),
        )
}

fn request_build_check(command: ToolCallId) -> ScriptStep {
    ScriptStep::Permission {
        after: BEAT,
        tool_call: command.clone(),
        options: permission_options(false),
        details: PermissionDetails {
            kind: ToolKind::Execute,
            subagent: Some(BUILD.into()),
            target: Some(avcode_events::PermissionTarget::CommandLine {
                command: "cargo check --locked".into(),
            }),
            ..PermissionDetails::default()
        },
        allowed: vec![failed_command(
            command.clone(),
            "Build configuration file missing.",
        )],
        rejected: vec![failed_command(command, "The command was declined.")],
    }
}

fn child(id: &str, item: NativeSubagentItem) -> ThreadEvent {
    ThreadEvent::NativeSubagentEntry {
        owning_turn_start: None,
        id: id.to_owned(),
        item,
    }
}

fn launch(id: &str, title: &str) -> ThreadEvent {
    ThreadEvent::ToolCall(ToolCall::new(ToolCallId::new(id), title, ToolKind::Other))
}

fn status(id: &str, title: &str, status: SubagentStatus) -> ThreadEvent {
    ThreadEvent::Subagent {
        id: id.to_owned(),
        title: Some(title.to_owned()),
        status,
        parent: None,
        tool_call: Some(ToolCallId::new(id)),
    }
}

fn failed_command(command: ToolCallId, detail: &str) -> ThreadEvent {
    child(
        BUILD,
        NativeSubagentItem::ToolCallUpdate(
            ToolCallUpdate::new(command)
                .status(ToolStatus::Failed)
                .content(vec![ToolCallContent::Text {
                    text: detail.into(),
                }]),
        ),
    )
}
