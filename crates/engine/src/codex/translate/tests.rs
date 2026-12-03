use super::*;
use crate::codex::settings::Settings;
use avcode_events::{
    PermissionMode, PermissionOptionId, PermissionOutcome, ToolCall, ToolCallContent, ToolKind,
    ToolStatus,
};
use serde_json::json;

mod approval_kind;
mod edge;
mod retained_output;

const ANSWER: &str = include_str!("../../../tests/recorded-sessions/codex/answer.ndjson");
const TOOLS: &str = include_str!("../../../tests/recorded-sessions/codex/tools.ndjson");
const ALLOW: &str = include_str!("../../../tests/recorded-sessions/codex/permission-allow.ndjson");
const REJECT: &str =
    include_str!("../../../tests/recorded-sessions/codex/permission-reject.ndjson");
const WITHDRAW: &str =
    include_str!("../../../tests/recorded-sessions/codex/permission-withdrawn.ndjson");
const INTERRUPTED: &str = include_str!("../../../tests/recorded-sessions/codex/interrupted.ndjson");
const ERROR: &str = include_str!("../../../tests/recorded-sessions/codex/error.ndjson");
const FOLLOW_UP: &str = include_str!("../../../tests/recorded-sessions/codex/follow-up.ndjson");
const RESUME: &str = include_str!("../../../tests/recorded-sessions/codex/resume.ndjson");
const DRIFT: &str = include_str!("../../../tests/recorded-sessions/codex/protocol-drift.ndjson");

#[test]
fn explains_an_async_question_once_without_treating_it_as_the_answer() {
    let trace = replay(
        include_str!("../../../tests/recorded-sessions/codex/async-question.ndjson"),
        "turn-1",
    );
    assert_eq!(answer(&trace), "");
    assert_eq!(stop(&trace), (StopReason::Completed, Failure::Other));
    let questions: Vec<_> = trace
        .iter()
        .flat_map(|update| &update.async_questions)
        .collect();
    let [
        crate::codex::async_questions::Update::Offer {
            offer,
            repeated: false,
        },
        crate::codex::async_questions::Update::Offer { repeated: true, .. },
    ] = questions.as_slice()
    else {
        panic!("expected an original question and its repeated completion");
    };
    assert_eq!(offer.item, "branch-question");
    assert_eq!(
        offer.request.questions[0].text,
        "Which branch should I use?"
    );
    assert!(
        offer.request.questions[0]
            .options
            .iter()
            .any(|option| option.label == "dev")
    );
}

fn messages(recorded: &str) -> impl Iterator<Item = (Message, bool)> + '_ {
    recorded
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| Message::decode(line.as_bytes()).unwrap())
}

fn replay(recorded: &str, turn: &str) -> Vec<Translation> {
    let mut translator = Translator::new("codex-thread".into(), turn.into());
    messages(recorded)
        .map(|(message, _)| translator.translate(message))
        .collect()
}

fn events(trace: &[Translation]) -> impl Iterator<Item = &ThreadEvent> {
    trace.iter().flat_map(|update| &update.events)
}

fn answer(trace: &[Translation]) -> String {
    events(trace)
        .filter_map(|event| match event {
            ThreadEvent::MessageChunk { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn stop(trace: &[Translation]) -> (StopReason, Failure) {
    trace
        .iter()
        .find_map(|update| match update.action {
            Some(Action::End { reason, failure }) => Some((reason, failure)),
            _ => None,
        })
        .unwrap()
}

#[test]
fn streams_one_answer_without_repeating_the_completed_item() {
    let trace = replay(ANSWER, "turn-1");
    assert_eq!(answer(&trace), "Hello, world.");
    assert_eq!(stop(&trace), (StopReason::Completed, Failure::Other));
}

#[test]
fn recovers_text_only_from_owned_completion_snapshots_including_failed_turns() {
    let trace = replay(
        include_str!("../../../tests/recorded-sessions/codex/text-boundaries.ndjson"),
        "turn-1",
    );
    assert_eq!(answer(&trace), "Checking.\n\nOne two.\n\nPartial answer.");
    assert_eq!(stop(&trace), (StopReason::Failed, Failure::SignedOut));
    let thought: String = events(&trace)
        .filter_map(|event| match event {
            ThreadEvent::ThoughtChunk { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(thought, "Summary 0\n\nSummary 1\n\nThought 0\n\nThought 1");
}

#[test]
fn native_timelines_resolve_early_ancestry_and_keep_independent_turns() {
    use avcode_events::{NativeSubagentItem, SubagentStatus};

    let trace = replay(
        include_str!("../../../tests/recorded-sessions/codex/native-timelines.ndjson"),
        "turn-1",
    );
    assert_eq!(answer(&trace), "Parent answer.");
    assert_eq!(stop(&trace), (StopReason::Completed, Failure::Other));
    for (child, expected) in [
        ("alpha", "Child "),
        ("beta", "Other child."),
        ("nested", "Nested answer."),
        ("unrelated", ""),
    ] {
        let text: String = events(&trace)
            .filter_map(|event| match event {
                ThreadEvent::NativeSubagentEntry {
                    id,
                    item: NativeSubagentItem::MessageChunk { text },
                    ..
                } if id == child => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, expected);
    }
    for (child, status) in [
        ("alpha", SubagentStatus::Completed),
        ("beta", SubagentStatus::Failed),
        ("nested", SubagentStatus::Cancelled),
    ] {
        let final_status = events(&trace)
            .filter_map(|event| match event {
                ThreadEvent::Subagent { id, status, .. } if id == child => Some(*status),
                _ => None,
            })
            .last();
        assert_eq!(final_status, Some(status), "{child}");
    }
    assert!(events(&trace).any(|event| matches!(event,
        ThreadEvent::Subagent { id, parent: Some(parent), .. } if id == "nested" && parent == "alpha")));
    assert!(events(&trace).any(|event| matches!(event,
        ThreadEvent::Subagent { id, tool_call: Some(tool), .. } if id == "alpha" && tool.0.ends_with("spawn"))));
    assert!(events(&trace).any(|event| matches!(event,
        ThreadEvent::NativeSubagentEntry { id, item: NativeSubagentItem::ToolCallUpdate(update), .. }
        if id == "alpha" && update.status == Some(ToolStatus::Completed))));
    assert!(
        trace
            .iter()
            .any(|out| out.notice == Some("ignored an incomplete text delta"))
    );
    assert!(trace.iter().any(|out| matches!(&out.action,
        Some(Action::Approve(approval)) if approval.details.subagent.as_deref() == Some("alpha"))));
    assert!(events(&trace).any(|event| matches!(event,
        ThreadEvent::NativeSubagentEntry { id, item: NativeSubagentItem::ToolCallUpdate(update), .. }
        if id == "beta" && matches!(&update.content, Some(content) if content == &[ToolCallContent::Text { text: "Check build configuration.".into() }]))));
}

#[test]
fn native_backlog_overflow_discards_only_unresolved_traffic() {
    use avcode_events::NativeSubagentItem;

    let mut translator = Translator::new("root".into(), "root-turn".into());
    let delta = json!({"threadId":"child","turnId":"ct","itemId":"message","delta":"a"});
    for _ in 0..128 {
        assert!(
            translator
                .route("item/agentMessage/delta", &delta)
                .notice
                .is_none()
        );
    }
    assert_eq!(
        translator.route("item/agentMessage/delta", &delta).notice,
        Some("native subagent backlog full")
    );
    let registration = translator.route(
        "thread/started",
        &json!({"thread":{"id":"child","parentThreadId":"root"}}),
    );
    assert_eq!(
        registration.events.iter().filter(|event| matches!(event,
            ThreadEvent::NativeSubagentEntry { id, item: NativeSubagentItem::MessageChunk { .. }, .. } if id == "child")).count(),
        128
    );
    assert_eq!(
        translator
            .route(
                "item/agentMessage/delta",
                &json!({
                    "threadId":"root","turnId":"root-turn","itemId":"message","delta":"parent"
                })
            )
            .events,
        [
            ThreadEvent::MessageItem {
                id: "message".into()
            },
            ThreadEvent::MessageChunk {
                text: "parent".into()
            },
        ]
    );
}

#[test]
fn streams_reasoning_and_reports_plan_and_tokens() {
    let trace = replay(TOOLS, "turn-1");
    let thoughts: Vec<_> = events(&trace)
        .filter_map(|event| match event {
            ThreadEvent::ThoughtChunk { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        thoughts.concat(),
        "Check the output.\n\nOpen the result.\n\nInspect the file."
    );
    assert!(events(&trace).any(|event| matches!(event, ThreadEvent::Plan { entries }
        if entries[0].status == PlanEntryStatus::Completed && entries[1].status == PlanEntryStatus::InProgress)));
    assert!(events(&trace).any(|event| matches!(
        event,
        ThreadEvent::Usage(Usage {
            input_tokens: Some(180),
            output_tokens: Some(43),
            total_tokens: None,
            context_used: Some(204),
            context_size: Some(1024),
        })
    )));
}

#[test]
fn reports_the_command_output_and_exit_status() {
    let trace = replay(TOOLS, "turn-1");
    let call = events(&trace)
        .find_map(|event| match event {
            ThreadEvent::ToolCall(call) if call.kind == ToolKind::Execute => Some(call),
            _ => None,
        })
        .unwrap();
    assert_eq!(call.title, "printf hello");
    let updates: Vec<_> = events(&trace)
        .filter_map(|event| match event {
            ThreadEvent::ToolCallUpdate(update) if update.id == call.id => Some(update),
            _ => None,
        })
        .collect();
    assert_eq!(updates.len(), 3);
    let mut running = call.clone();
    for (update, (suffix, projected)) in updates.iter().zip([("hel", "hel"), ("lo", "hello")]) {
        assert!(update.content.is_none());
        assert_eq!(update.terminal_patch.as_ref().unwrap().text, suffix);
        running.apply(update);
        assert_eq!(
            running.content,
            [ToolCallContent::Terminal {
                exit_code: None,
                output: projected.into(),
            }]
        );
    }
    assert_eq!(
        updates[2].content,
        Some(vec![
            ToolCallContent::Terminal {
                exit_code: Some(0),
                output: "hello".into()
            },
            ToolCallContent::Text {
                text: "Exit status 0".into()
            },
        ])
    );
    assert_eq!(updates[2].status, Some(ToolStatus::Completed));
}

#[test]
fn streams_terminal_edits_and_settles_only_unfinished_items() {
    let trace = replay(
        include_str!("../../../tests/recorded-sessions/codex/terminal-tail.ndjson"),
        "turn-1",
    );
    let updates = |id: &str| {
        events(&trace)
            .filter_map(|event| match event {
                ThreadEvent::ToolCallUpdate(update) if update.id.0.ends_with(id) => Some(update),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let finished = updates("done");
    assert_eq!(finished.len(), 4);
    let mut tool = ToolCall::new(finished[0].id.clone(), "Run command", ToolKind::Execute);
    for (index, (update, expected)) in finished
        .iter()
        .zip(["first\n", "first\n10%", "first\n100%", "first\n100%"])
        .enumerate()
    {
        tool.apply(update);
        assert_eq!(
            tool.content[0],
            ToolCallContent::Terminal {
                exit_code: (index == 3).then_some(0),
                output: expected.into()
            }
        );
    }
    assert_eq!(finished[3].status, Some(ToolStatus::Completed));
    assert_eq!(stop(&trace).0, StopReason::Cancelled);
}

#[test]
fn maps_file_diffs_search_fetch_and_other_tools() {
    let trace = replay(TOOLS, "turn-1");
    let calls: Vec<_> = events(&trace)
        .filter_map(|event| match event {
            ThreadEvent::ToolCall(call) => Some(call),
            _ => None,
        })
        .collect();
    assert!(calls.iter().any(|call| call.kind == ToolKind::Edit
        && matches!(
            &call.content[..], [ToolCallContent::Diff(diff)]
            if diff.path == "greeting.txt" && diff.old_text.as_deref() == Some("Greeting\nold\n")
                && diff.new_text == "Greeting\nnew\n"
        )));
    assert!(
        calls
            .iter()
            .any(|call| call.title == "Rust" && call.kind == ToolKind::Search)
    );
    assert!(
        calls
            .iter()
            .any(|call| call.title == "https://example.org" && call.kind == ToolKind::Fetch)
    );
    assert!(
        calls
            .iter()
            .any(|call| call.title == "catalog: lookup" && call.kind == ToolKind::Other)
    );
    assert!(
        calls
            .iter()
            .any(|call| call.title == "check" && call.status == ToolStatus::Failed)
    );
    assert!(
        events(&trace).any(|event| matches!(event, ThreadEvent::ToolCallUpdate(update)
        if update.content == Some(vec![ToolCallContent::Text { text: "Found it.".into() }])))
    );
}

#[test]
fn approval_answers_use_the_server_request_id_and_only_grant_once() {
    for (recording, wire_id, option, decision, kind) in [
        (
            ALLOW,
            json!("permission"),
            "acceptForThread",
            "accept",
            ToolKind::Execute,
        ),
        (REJECT, json!(7), "decline", "decline", ToolKind::Edit),
    ] {
        let trace = replay(recording, "turn-1");
        let request = trace
            .iter()
            .find_map(|update| match update.action.as_ref() {
                Some(Action::Approve(request)) => Some(request),
                _ => None,
            })
            .unwrap();
        assert_eq!(request.details.kind, kind);
        if kind == ToolKind::Edit {
            assert_eq!(request.details.paths, ["{{cwd}}/greeting.txt"]);
            assert!(request.details.engine_decides);
            assert!(request.details.grant.is_none());
        }
        let outcome = PermissionOutcome::Selected {
            option: PermissionOptionId::new(option),
        };
        assert_eq!(
            request.kind.answer(&request.id, &outcome),
            json!({"id":wire_id,"result":{"decision":decision}})
        );
    }
}

#[test]
fn withdrawal_distinguishes_numeric_and_string_ids() {
    let trace = replay(WITHDRAW, "turn-1");
    let keys: Vec<_> = trace
        .iter()
        .filter_map(|update| match update.action.as_ref() {
            Some(Action::Withdraw { id, .. }) => Some(id.key()),
            _ => None,
        })
        .collect();
    assert_eq!(keys, ["number:7", "string:7"]);
}

#[test]
fn reports_interruption_and_retains_the_final_error_category() {
    let trace = replay(INTERRUPTED, "turn-1");
    assert_eq!(stop(&trace), (StopReason::Cancelled, Failure::Other));
    let trace = replay(ERROR, "turn-1");
    assert_eq!(stop(&trace), (StopReason::UsageLimit, Failure::Limit));
    assert!(answer(&trace).is_empty());
}

#[test]
fn rejects_unowned_output_and_ignores_new_protocol_fields() {
    let trace = replay(FOLLOW_UP, "turn-2");
    assert_eq!(answer(&trace), "Second turn.");
    let trace = replay(DRIFT, "turn-1");
    assert_eq!(answer(&trace), "Still working.");
    assert_eq!(
        trace
            .iter()
            .filter(|update| update.notice.is_some())
            .count(),
        3
    );
    assert!(messages(DRIFT).any(|(_, extra)| extra));
}

#[test]
fn accepts_resumed_settings_and_does_not_reset_for_arbitrary_rpc_errors() {
    let (
        Message::Response {
            result: Ok(result), ..
        },
        _,
    ) = messages(RESUME).next().unwrap()
    else {
        panic!("expected the recorded thread resume response");
    };
    assert_eq!(
        Settings::for_mode(PermissionMode::Ask)
            .thread_id(&result, "thread/resume", "{{cwd}}")
            .unwrap(),
        "codex-thread"
    );
    let rpc = json!({"code":-32600,"message":"no rollout found for thread id codex-thread"});
    assert!(super::super::error::Error::rpc("thread/resume", &rpc).missing_thread());
    assert!(!super::super::error::Error::rpc("turn/start", &rpc).missing_thread());
    let blocked = json!({"code":-32600,"message":"rollout already locked"});
    assert!(!super::super::error::Error::rpc("thread/resume", &blocked).missing_thread());
}

#[test]
fn thread_grants_cover_only_plain_commands_with_bounded_exact_names() {
    let plain = json!({
        "threadId":"codex-thread", "turnId":"turn-1", "itemId":"shell",
        "kind":"command", "command":"printf hello", "cwd":"/project",
        "availableDecisions":["accept","cancel"]
    });
    let grant = |params| {
        let mut translator = Translator::new("codex-thread".into(), "turn-1".into());
        let Action::Approve(request) = translator
            .translate(Message::Request {
                id: RequestId::Number(1_u64.into()),
                method: "item/commandExecution/requestApproval".into(),
                params,
            })
            .action
            .unwrap()
        else {
            panic!("expected a command permission request");
        };
        request.details.grant
    };
    assert_eq!(
        grant(plain.clone()).as_deref(),
        Some(r#"["codex-command","/project","printf hello"]"#)
    );
    for (key, value) in [
        ("proposedExecpolicyAmendment", json!(["printf"])),
        (
            "proposedNetworkPolicyAmendments",
            json!([{"host":"example.org","action":"allow"}]),
        ),
        (
            "networkApprovalContext",
            json!({"host":"example.org","protocol":"https"}),
        ),
        (
            "availableDecisions",
            json!(["accept", "acceptForSession", "cancel"]),
        ),
        ("availableDecisions", Value::Null),
        ("command", json!("x".repeat(4097))),
        ("cwd", json!("relative")),
        ("kind", json!({})),
        ("environmentId", json!({})),
    ] {
        let mut params = plain.clone();
        params[key] = value;
        assert_eq!(grant(params), None, "{key}");
    }
}

#[test]
fn a_reannounced_codex_item_publishes_a_new_call_in_its_timeline() {
    let trace = replay(
        include_str!("../../../tests/recorded-sessions/codex/reused-tool.ndjson"),
        "turn",
    );
    let commands: Vec<_> = events(&trace)
        .filter_map(|event| match event {
            ThreadEvent::ToolCall(call) => call.raw_input.as_deref(),
            _ => None,
        })
        .collect();
    assert_eq!(commands.len(), 2);
    assert!(commands[1].contains("printf replacement"));
}

mod gaps;
