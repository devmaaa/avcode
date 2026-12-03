use std::time::Duration;

use avcode_events::{
    PermissionMode, PermissionOption, PermissionOptionId, PermissionOptionKind, PlanEntry,
    PlanEntryPriority, PlanEntryStatus, SubagentStatus, ThreadEvent, ToolCall, ToolCallId,
    ToolCallUpdate, ToolKind, ToolStatus,
};

use crate::driver::PermissionDetails;

use super::{
    MARKDOWN_TOUR, Script, ScriptStep, charts, delegation_examples, native, questions, tools, tour,
    worst_case,
};

pub(super) const LONG_THREAD: &str = "long-thread";
pub(super) const CATALOGUE: &[(&str, &str)] = &[
    (MARKDOWN_TOUR, "Markdown tour"),
    ("tool-calls", "Tool calls"),
    ("native-subagents", "Native subagent timelines"),
    ("delegation-review", "Delegated review"),
    ("delegation-refused", "Refused delegation"),
    ("delegation-limit", "Delegation limit"),
    ("delegation-cancel", "Cancel a delegation"),
    ("delegation-wait", "Delegation waiting for permission"),
    ("delegation-stop", "Stop a delegated subtree"),
    ("delegation-restart", "Recover delegation results"),
    (charts::COMPARE_BUILD_TIMES, "Compare build times"),
    (charts::BENCHMARK_TOUR, "Benchmark tour"),
    (charts::CHART_EDGE_CASES, "Chart edge cases"),
    ("permission", "Permission request"),
    ("question-options", "Question with options"),
    ("question-group", "Several questions"),
    ("question-multi-select", "Multiple choices and free text"),
    ("question-withdrawn", "Withdrawn question"),
    ("question-secret", "Declined secret question"),
    ("question-native", "Native subagent question"),
    ("question-delegated", "Delegated thread question"),
    ("permission-modes", "Permission modes"),
    ("permission-mode-change", "Harness permission mode change"),
    ("failed-turn", "Failed turn"),
    ("cancelled-turn", "Cancel mid-stream"),
    ("burst", "Streaming burst"),
    (LONG_THREAD, "Thousand messages"),
    (worst_case::WORST, "Worst case"),
    (worst_case::EMPTY, "Worst case: empty"),
    (worst_case::ONE, "Worst case: one of each"),
    (worst_case::MAXIMUM, "Worst case: engine maximum"),
    (worst_case::FAILED, "Worst case: failed turn"),
];

const BEAT: Duration = Duration::from_millis(130);

pub(super) fn scripts() -> impl Iterator<Item = (&'static str, Script)> {
    CATALOGUE
        .iter()
        .map(|&(name, _)| {
            let script = match name {
                MARKDOWN_TOUR => tour::script(),
                "tool-calls" => tools::script(),
                "native-subagents" => native::script(),
                charts::COMPARE_BUILD_TIMES => charts::compare_build_times(),
                charts::BENCHMARK_TOUR => charts::benchmark_tour(),
                charts::CHART_EDGE_CASES => charts::edge_cases(),
                "permission" => permission(),
                name if name.starts_with("question-") => questions::script(name),
                "permission-modes" => permission_modes(),
                "permission-mode-change" => Script::new()
                    .report_permission_mode(BEAT, PermissionMode::FullAccess)
                    .report_permission_mode(BEAT, PermissionMode::ReadOnly),
                "failed-turn" => failed(),
                "cancelled-turn" => cancelled(),
                "burst" => burst(),
                LONG_THREAD => long_thread(),
                name if name.starts_with(worst_case::WORST) => worst_case::script(name),
                _ => delegation_examples::script(name),
            };
            (name, script)
        })
        .chain(delegation_examples::children())
        .chain([(questions::CHILD, questions::script(questions::CHILD))])
}

fn permission() -> Script {
    let id = ToolCallId::new("permission-write");
    let command =
        "printf '%s\\n' '- Keep the cache local.' '- Verify the replay order.' > review-notes.md";
    let mut call = ToolCall::new(id.clone(), "Write review-notes.md", ToolKind::Execute);
    call.raw_input = Some(serde_json::json!({ "command": command }).to_string());
    let mut script = Script::new()
        .emit(BEAT, message("The report is ready to write."))
        .emit(BEAT, ThreadEvent::ToolCall(call));
    script.steps.push(ScriptStep::Permission {
        after: BEAT,
        tool_call: id.clone(),
        options: permission_options(true),
        details: PermissionDetails {
            kind: ToolKind::Execute,
            grant: Some(command.into()),
            ..PermissionDetails::default()
        },
        allowed: vec![
            ThreadEvent::ToolCallUpdate(ToolCallUpdate::new(id.clone()).status(ToolStatus::InProgress)),
            ThreadEvent::ToolCallUpdate(ToolCallUpdate::new(id.clone()).status(ToolStatus::Completed)),
            message("Wrote `review-notes.md` with the findings."),
        ],
        rejected: vec![
            ThreadEvent::ToolCallUpdate(ToolCallUpdate::new(id).status(ToolStatus::Failed)),
            message("The file was left as it was. Here are the notes in the thread.\n\n- Keep the cache local.\n- Verify the replay order."),
        ],
    });
    script
}

fn permission_modes() -> Script {
    let mut script = Script::new();
    for (index, (title, kind, path, grant)) in [
        (
            "Read review notes",
            ToolKind::Read,
            Some("review-notes.md"),
            None,
        ),
        (
            "Edit review notes",
            ToolKind::Edit,
            Some("review-notes.md"),
            None,
        ),
        (
            "Edit notes outside the folder",
            ToolKind::Edit,
            Some("../notes.md"),
            None,
        ),
        (
            "Run cargo test",
            ToolKind::Execute,
            None,
            Some("cargo test"),
        ),
        (
            "Run cargo test again",
            ToolKind::Execute,
            None,
            Some("cargo test"),
        ),
        (
            "Run cargo test one more time",
            ToolKind::Execute,
            None,
            Some("cargo test"),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let id = ToolCallId::new(format!("permission-{index}"));
        script = script.emit(
            BEAT,
            ThreadEvent::ToolCall(ToolCall::new(id.clone(), title, kind)),
        );
        script.steps.push(ScriptStep::Permission {
            after: BEAT,
            tool_call: id.clone(),
            options: permission_options(grant.is_some()),
            details: PermissionDetails {
                target: None,
                kind,
                paths: path.map(str::to_owned).into_iter().collect(),
                grant: grant.map(str::to_owned),
                engine_decides: kind == ToolKind::Edit,
                subagent: None,
            },
            allowed: vec![ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(id.clone()).status(ToolStatus::Completed),
            )],
            rejected: vec![ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(id).status(ToolStatus::Failed),
            )],
        });
    }
    script
}

pub(super) fn permission_options(grant: bool) -> Vec<PermissionOption> {
    use PermissionOptionKind::{AllowAlways, AllowOnce, RejectOnce};
    [
        ("allow", "Allow once", AllowOnce),
        ("always", "Always allow", AllowAlways),
        ("reject", "Reject", RejectOnce),
    ]
    .into_iter()
    .filter(|(_, _, kind)| *kind != AllowAlways || grant)
    .map(|(id, label, kind)| PermissionOption {
        id: PermissionOptionId::new(id),
        label: label.into(),
        kind,
    })
    .collect()
}

fn failed() -> Script {
    let mut script = Script::new().emit(
        BEAT,
        message("I found the test entry point and started checking the fixture."),
    );
    script.steps.push(ScriptStep::Fail {
        after: Duration::from_millis(450),
        detail: "The scripted session ended while reading the fixture.".into(),
    });
    script
}

fn cancelled() -> Script {
    let mut script = Script::new().emit(BEAT, message("## Checking the test cases\n\n"));
    for n in 1..=60 {
        script = script.emit(
            Duration::from_millis(450),
            message(format!("- Case {n:02} passed the replay check.\n")),
        );
    }
    script
}

fn burst() -> Script {
    let mut text =
        String::from("## Streaming report\n\nEach stage reuses the same replay input.\n");
    for (lang, line) in [
        (
            "rust",
            "let record = entries.get({n}).map(|entry| entry.seq);",
        ),
        (
            "python",
            "assert records[{n}].sequence == expected_sequence",
        ),
        ("sh", "printf 'checking record %s\\n' {n}"),
    ] {
        text.push_str(&format!("\n### {lang} example\n\n```{lang}\n"));
        for n in 1..=38 {
            text.push_str(&line.replace("{n}", &n.to_string()));
            text.push('\n');
        }
        text.push_str("```\n\n");
    }
    text.push_str("The replay finished with every entry in sequence.\n");

    let mut script = Script::new().stream_message(Duration::ZERO, &text, &[1, 2, 3, 4]);
    for step in script.steps.iter_mut().step_by(8) {
        if let ScriptStep::Emit { after, .. } = step {
            *after = Duration::from_millis(5);
        }
    }
    script
}

fn long_thread() -> Script {
    Script::new().emit(
        Duration::ZERO,
        message(
            "The entry is present in the **thread log**. Its sequence number matches the replay.",
        ),
    )
}

pub(super) fn message(text: impl Into<String>) -> ThreadEvent {
    ThreadEvent::MessageChunk { text: text.into() }
}

pub(super) fn plan(active: usize) -> ThreadEvent {
    let entries = [
        "Read the thread log",
        "Update the replay check",
        "Run the tests",
    ]
    .into_iter()
    .enumerate()
    .map(|(index, content)| PlanEntry {
        content: content.into(),
        priority: PlanEntryPriority::Medium,
        status: match index.cmp(&active) {
            std::cmp::Ordering::Less => PlanEntryStatus::Completed,
            std::cmp::Ordering::Equal => PlanEntryStatus::InProgress,
            std::cmp::Ordering::Greater => PlanEntryStatus::Pending,
        },
    })
    .collect();
    ThreadEvent::Plan { entries }
}

pub(super) fn subagent(status: SubagentStatus) -> ThreadEvent {
    ThreadEvent::Subagent {
        id: "review".into(),
        status,
        title: Some("Check replay cases".into()),
        parent: None,
        tool_call: None,
    }
}
