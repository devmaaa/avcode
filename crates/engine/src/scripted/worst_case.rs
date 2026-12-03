//! Prepared worst-case demos: the same interface fed with the realistic
//! worst values a harness or a person produces, the longest values the
//! engine accepts, nothing at all, and exactly one of everything. They sit
//! in the Demos list beside the ordinary demos, so the two can be compared
//! in the live window. Prepared data only; no harness sends these.

mod values;

use std::time::Duration;

use avcode_events::{
    Delegate, DelegationCall, Harness, PermissionOption, PermissionOptionId, PermissionOptionKind,
    PlanEntry, PlanEntryPriority, PlanEntryStatus, Question, QuestionOption, QuestionRequest,
    ThreadEvent, ToolCall, ToolCallId, ToolKind,
};

use super::catalogue::message;
use super::{Script, ScriptDelegation, ScriptDelegationMatch, ScriptStep, ScriptTool};

pub(super) const WORST: &str = "worst-case";
pub(super) const EMPTY: &str = "worst-case-empty";
pub(super) const ONE: &str = "worst-case-one";
pub(super) const MAXIMUM: &str = "worst-case-maximum";
pub(super) const FAILED: &str = "worst-case-failed";

const BEAT: Duration = Duration::from_millis(130);
/// The most permission requests the Claude driver keeps waiting at once;
/// the scripted driver itself has no limit.
const MAX_PERMISSIONS: usize = 32;
/// The most delegations the engine admits in one cohort.
const COHORT: usize = 6;

pub(super) fn script(name: &str) -> Script {
    match name {
        WORST => worst(),
        ONE => one(),
        MAXIMUM => maximum(),
        FAILED => failed(),
        // The empty demo: a turn that says nothing and ends.
        _ => Script::new(),
    }
}

fn worst() -> Script {
    let mut script = Script::new()
        .stream_message(Duration::from_millis(20), values::REPLY, &[24])
        .emit(BEAT, plan(&values::PLAN))
        .emit(
            BEAT,
            ThreadEvent::ThoughtChunk {
                text: "The person pasted a 16 KiB brief; I’ll hand it on as it is.".into(),
            },
        );
    for (index, title) in values::TITLES.iter().take(4).enumerate() {
        let harness = [Harness::Codex, Harness::ClaudeCode, Harness::Antigravity][index % 3];
        let task = if index == 0 {
            values::long_task()
        } else {
            format!("{title}\n\nCheck the replay order and report back.")
        };
        script = launch(script, &format!("worst-{index}"), title, &task, harness);
    }
    let requests = vec![
        command("worst-heredoc", values::HEREDOC, values::HEREDOC),
        command("worst-unbroken", values::UNBROKEN, values::UNBROKEN),
        edit("worst-path", values::DEEP_PATH),
        fetch("worst-url", values::URL),
        command(
            "worst-markup",
            "<script>alert(1)</script> **bold** &amp;",
            "echo '<script>alert(1)</script>' && printf '%s' '**bold** &amp;'",
        ),
        command(
            "worst-rtl",
            "مراجعة ترتيب إعادة التشغيل",
            "git log --oneline -- 'مراجعة/ترتيب.md'",
        ),
    ];
    script = ask_all(script, requests, claude_options);
    for index in 0..4 {
        script = settle(script, &format!("worst-{index}"));
    }
    script
        .ask_question(
            BEAT,
            QuestionRequest {
                title: Some(values::HEADER.into()),
                questions: vec![
                    question("calibration", values::QUESTION, &values::OPTIONS, true),
                    question("one", "J?", &values::OPTIONS[1..2], false),
                ],
                ..QuestionRequest::default()
            },
        )
        .emit(
            BEAT,
            message("Applied. 0 errors, 1 warning, 1,284 threads checked."),
        )
        .on_wake(Script::new().emit(
            Duration::ZERO,
            message("Every delegated thread reported back; one could not start."),
        ))
}

fn one() -> Script {
    let script = Script::new()
        .emit(BEAT, message("k"))
        .emit(BEAT, plan(&["J"]));
    let script = launch(script, "one", "J", "J", Harness::Codex);
    let script = ask_all(
        script,
        vec![command("one", "ls", "ls")],
        // A harness that offers a single choice: allow, with no refusal.
        |id| vec![option(id, "allow", "Yes", PermissionOptionKind::AllowOnce)],
    );
    settle(script, "one")
        .ask_question(
            BEAT,
            QuestionRequest {
                questions: vec![question("one", "J?", &values::OPTIONS[1..2], false)],
                ..QuestionRequest::default()
            },
        )
        .on_wake(Script::new().emit(Duration::ZERO, message("1 agent done.")))
}

fn maximum() -> Script {
    let task = values::long_task();
    let mut script = Script::new().emit(BEAT, message("Starting the full cohort."));
    for index in 0..COHORT {
        let harness = [Harness::Codex, Harness::ClaudeCode, Harness::Antigravity][index % 3];
        let title = values::TITLES[index % values::TITLES.len()];
        script = launch(script, &format!("max-{index}"), title, &task, harness);
    }
    let requests = (0..MAX_PERMISSIONS)
        .map(|index| match index % 4 {
            0 => command(&format!("max-{index}"), values::HEREDOC, values::HEREDOC),
            1 => edit(&format!("max-{index}"), values::DEEP_PATH),
            2 => fetch(&format!("max-{index}"), values::URL),
            _ => command(&format!("max-{index}"), values::UNBROKEN, values::UNBROKEN),
        })
        .collect();
    script = ask_all(script, requests, claude_options);
    for index in 0..COHORT {
        script = settle(script, &format!("max-{index}"));
    }
    let options: Vec<(&str, Option<&str>)> = (0..48)
        .map(|index| values::OPTIONS[index % values::OPTIONS.len()])
        .collect();
    let labels: Vec<String> = (0..options.len())
        .map(|index| format!("{} ({})", options[index].0, index + 1))
        .collect();
    let options: Vec<(&str, Option<&str>)> = labels
        .iter()
        .zip(&options)
        .map(|(label, (_, description))| (label.as_str(), *description))
        .collect();
    script
        .ask_question(
            BEAT,
            QuestionRequest {
                title: Some(values::HEADER.into()),
                questions: (0..4)
                    .map(|index| {
                        question(&format!("q{index}"), values::QUESTION, &options, index != 1)
                    })
                    .collect(),
                ..QuestionRequest::default()
            },
        )
        .on_wake(Script::new())
}

fn failed() -> Script {
    let mut script = Script::new().emit(BEAT, message(values::REPLY)).emit(
        BEAT,
        crate::question_notice::QuestionProblem::Secret.notice("Claude Code", None),
    );
    script.steps.push(ScriptStep::Fail {
        after: BEAT,
        detail: values::FAILURE.into(),
    });
    script
}

fn launch(script: Script, bind: &str, title: &str, task: &str, harness: Harness) -> Script {
    script.delegation(ScriptDelegation::Submit {
        bind: bind.into(),
        tool: ScriptTool::Call(DelegationCall::Delegate(Delegate {
            client_request_id: bind.into(),
            task: task.into(),
            title: Some(title.into()),
            harness: Some(harness),
            model: None,
            permission_mode: None,
        })),
    })
}

fn settle(script: Script, bind: &str) -> Script {
    script.delegation(ScriptDelegation::Branch {
        bind: bind.into(),
        outcome: ScriptDelegationMatch::Success,
        matched: Vec::new(),
        otherwise: vec![message("This assignment did not start.")],
    })
}

/// The tool calls, then every request waiting at once.
fn ask_all(
    mut script: Script,
    calls: Vec<ToolCall>,
    options: impl Fn(&str) -> Vec<PermissionOption>,
) -> Script {
    let mut requests = Vec::new();
    for call in calls {
        requests.push((call.id.clone(), options(&call.id.0)));
        script = script.emit(BEAT, ThreadEvent::ToolCall(call));
    }
    script.ask_permissions(BEAT, requests)
}

fn command(id: &str, title: &str, command: &str) -> ToolCall {
    let mut call = ToolCall::new(ToolCallId::new(id), title, ToolKind::Execute);
    call.raw_input = Some(
        serde_json::json!({ "command": command, "description": title, "timeout": 600_000 })
            .to_string(),
    );
    call
}

fn edit(id: &str, path: &str) -> ToolCall {
    let mut call = ToolCall::new(ToolCallId::new(id), format!("Edit {path}"), ToolKind::Edit);
    call.raw_input = Some(
        serde_json::json!({
            "file_path": path,
            "old_string": "const SEAM_DARK: Rgba = rgba(0x000000eb);",
            "new_string": "const SEAM_DARK: Rgba = rgba(0x000000ea); // Đặng Thị Ngọc Hân, QA",
        })
        .to_string(),
    );
    call
}

fn fetch(id: &str, url: &str) -> ToolCall {
    let mut call = ToolCall::new(ToolCallId::new(id), format!("Fetch {url}"), ToolKind::Fetch);
    call.raw_input = Some(serde_json::json!({ "url": url, "prompt": "Summarize" }).to_string());
    call
}

/// Claude Code's three choices, in its own words.
fn claude_options(id: &str) -> Vec<PermissionOption> {
    vec![
        option(id, "yes", "Yes", PermissionOptionKind::AllowOnce),
        option(
            id,
            "always",
            values::ALWAYS_LABEL,
            PermissionOptionKind::AllowAlways,
        ),
        option(
            id,
            "no",
            values::REJECT_LABEL,
            PermissionOptionKind::RejectOnce,
        ),
    ]
}

fn option(id: &str, suffix: &str, label: &str, kind: PermissionOptionKind) -> PermissionOption {
    PermissionOption {
        id: PermissionOptionId::new(format!("{id}-{suffix}")),
        label: label.into(),
        kind,
    }
}

fn question(key: &str, text: &str, options: &[(&str, Option<&str>)], free: bool) -> Question {
    Question {
        key: key.into(),
        header: Some(values::HEADER.into()),
        text: text.into(),
        options: options
            .iter()
            .map(|&(label, description)| QuestionOption {
                label: label.into(),
                description: description.map(str::to_owned),
            })
            .collect(),
        multi_select: free,
        free_text: free,
        required: true,
    }
}

fn plan(entries: &[&str]) -> ThreadEvent {
    ThreadEvent::Plan {
        entries: entries
            .iter()
            .enumerate()
            .map(|(index, content)| PlanEntry {
                content: (*content).into(),
                priority: PlanEntryPriority::Medium,
                status: match index {
                    0 => PlanEntryStatus::Completed,
                    1 => PlanEntryStatus::InProgress,
                    _ => PlanEntryStatus::Pending,
                },
            })
            .collect(),
    }
}
