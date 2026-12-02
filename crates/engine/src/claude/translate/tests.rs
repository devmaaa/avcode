use std::path::Path;

use avcode_events::{Diff, StopReason, SubagentStatus, ThreadEvent, ToolKind, ToolStatus, Usage};
use serde_json::{Value, json};

use super::{Action, Notice, Permission, Translator};

#[derive(Default)]
struct RecordedTurn {
    events: Vec<ThreadEvent>,
    permissions: Vec<Permission>,
    notices: Vec<Notice>,
    malformed: usize,
    ended: Option<(StopReason, Option<String>)>,
}

fn replay(translator: &mut Translator, file: &str) -> RecordedTurn {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/recorded-sessions/claude")
        .join(file);
    let text = std::fs::read_to_string(path).expect("read recorded session");
    let mut trace = RecordedTurn::default();
    assert!(text.lines().next().unwrap().starts_with("# Claude Code "));
    for line in text
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            trace.malformed += 1;
            continue;
        };
        let out = translator.translate(&message);
        trace.events.extend(out.events);
        trace.notices.extend(out.notices);
        match out.action {
            Some(Action::Permission(permission)) => trace.permissions.push(permission),
            Some(Action::End { reason, detail }) => {
                assert!(
                    trace
                        .ended
                        .replace((reason, detail.map(|error| error.to_string())))
                        .is_none()
                );
            }
            None => {}
            other => panic!("unexpected action: {other:?}"),
        }
    }
    trace
}

impl RecordedTurn {
    fn text(&self) -> String {
        self.events
            .iter()
            .filter_map(|event| match event {
                ThreadEvent::MessageChunk { text } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    fn calls(&self) -> Vec<avcode_events::ToolCall> {
        let mut calls = Vec::new();
        for event in &self.events {
            match event {
                ThreadEvent::ToolCall(call) => calls.push(call.clone()),
                ThreadEvent::ToolCallUpdate(update) => calls
                    .iter_mut()
                    .find(|call| call.id == update.id)
                    .expect("an announced call")
                    .apply(update),
                _ => {}
            }
        }
        calls
    }
}

#[test]
fn captured_read_preserves_the_call_answer_and_usage() {
    let turn = replay(&mut Translator::default(), "read.ndjson");
    assert_eq!(turn.text(), "The file contains a short greeting.");
    assert_eq!(turn.ended, Some((StopReason::Completed, None)));
    assert_eq!(turn.malformed, 0);
    let calls = turn.calls();
    assert_eq!(calls.len(), 1);
    let read = &calls[0];
    assert_eq!(read.title, "Read /project/greeting.txt");
    assert_eq!(read.kind, ToolKind::Read);
    assert_eq!(read.status, ToolStatus::Completed);
    assert_eq!(read.locations[0].path, "/project/greeting.txt");
    assert_eq!(
        read.raw_input.as_deref(),
        Some(r#"{"file_path":"/project/greeting.txt"}"#)
    );
    assert!(
        read.raw_output
            .as_ref()
            .unwrap()
            .contains("Hello from the recorded session.")
    );
    assert!(turn.events.contains(&ThreadEvent::Usage(Usage {
        input_tokens: Some(4),
        output_tokens: Some(144),
        total_tokens: None,
        context_used: Some(45_252),
        context_size: Some(1_000_000),
    })));
}

#[test]
fn streamed_thought_edit_terminal_output_and_failed_read() {
    use avcode_events::ToolCallContent::{Diff as DiffContent, Terminal};

    let turn = replay(&mut Translator::default(), "tools.ndjson");
    assert_eq!(turn.ended, Some((StopReason::Completed, None)));
    assert_eq!(turn.text(), "Hello 🦀 and goodbye. Again. Again.");
    let thoughts: Vec<_> = turn
        .events
        .iter()
        .filter_map(|event| match event {
            ThreadEvent::ThoughtChunk { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(thoughts, ["Check first."]);
    let calls = turn.calls();
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[0].kind, ToolKind::Edit);
    assert_eq!(calls[0].status, ToolStatus::Completed);
    assert_eq!(
        calls[0].content[0],
        DiffContent(Diff {
            operation: Some(avcode_events::DiffOperation::Modified),
            unified_patch: None,
            path: "greeting.txt".into(),
            old_text: Some("hello".into()),
            new_text: "hello again".into(),
        })
    );
    assert_eq!(calls[1].title, "Bash Print the greeting");
    assert_eq!(calls[1].kind, ToolKind::Execute);
    assert_eq!(
        calls[1].content,
        vec![Terminal {
            exit_code: None,
            output: "hello again\n".into()
        }]
    );
    assert_eq!(calls[2].status, ToolStatus::Failed);
    assert_eq!(calls[2].locations[0].line, Some(3));
}

#[test]
fn permissions_refer_to_the_call_and_results_reflect_the_answer() {
    for (file, status) in [
        ("permission-allow.ndjson", ToolStatus::Completed),
        ("permission-reject.ndjson", ToolStatus::Failed),
    ] {
        let turn = replay(&mut Translator::default(), file);
        assert_eq!(turn.ended, Some((StopReason::Completed, None)));
        assert_eq!(turn.permissions.len(), 1);
        let permission = &turn.permissions[0];
        assert_eq!(permission.request_id, "request-permission");
        assert_eq!(permission.input, json!({ "command": "printf done" }));
        let calls = turn.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(permission.tool_call, calls[0].id);
        assert_eq!(calls[0].status, status);
    }
}

#[test]
fn result_errors_and_interruption_keep_their_stop_reason() {
    let error = replay(&mut Translator::default(), "error.ndjson");
    assert_eq!(
        error.ended,
        Some((
            StopReason::Failed,
            Some(
                "Claude Code reported a turn error. Check Claude Code and resend your message."
                    .into()
            )
        ))
    );
    assert!(
        error
            .events
            .iter()
            .any(|event| matches!(event, ThreadEvent::Usage(_)))
    );
    let interrupted = replay(&mut Translator::default(), "interrupted.ndjson");
    assert_eq!(interrupted.ended, Some((StopReason::Cancelled, None)));
    assert_eq!(interrupted.text(), "Before interruption.");
}

#[test]
fn native_subagent_frames_do_not_enter_parent_text() {
    let turn = replay(&mut Translator::default(), "subagent.ndjson");
    let statuses: Vec<_> = turn
        .events
        .iter()
        .filter_map(|event| match event {
            ThreadEvent::Subagent { id, status, .. } => {
                assert_eq!(id, "tool-agent");
                Some(*status)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        statuses,
        [
            SubagentStatus::Started,
            SubagentStatus::Running,
            SubagentStatus::Completed
        ]
    );
    assert_eq!(turn.text(), "The review is complete.");
}

#[test]
fn unknown_types_unknown_fields_and_malformed_json_leave_the_turn_alive() {
    let turn = replay(&mut Translator::default(), "protocol-drift.ndjson");
    assert_eq!(turn.malformed, 1);
    assert!(
        turn.notices
            .contains(&Notice::UnknownMessage("Claude message type"))
    );
    assert!(
        turn.notices
            .contains(&Notice::UnknownFields("Claude message"))
    );
    assert!(
        turn.notices
            .contains(&Notice::UnknownFields("content delta"))
    );
    assert_eq!(turn.text(), "Still here.");
    assert_eq!(turn.ended, Some((StopReason::Completed, None)));
}

#[test]
fn a_follow_up_result_without_init_is_translated() {
    let turn = replay(&mut Translator::default(), "follow-up.ndjson");
    assert_eq!(turn.text(), "Same harness session.");
    assert_eq!(turn.ended, Some((StopReason::Completed, None)));
}

#[test]
fn model_stop_reasons_remain_distinct() {
    for (subtype, stop_reason, is_error, expected) in [
        ("success", "max_tokens", false, StopReason::MaxTokens),
        (
            "success",
            "model_context_window_exceeded",
            false,
            StopReason::ContextWindowExceeded,
        ),
        ("success", "refusal", false, StopReason::Refusal),
        ("error_max_turns", "", true, StopReason::MaxTurnRequests),
    ] {
        let action = Translator::default().translate(&json!({
            "type": "result", "subtype": subtype, "stop_reason": stop_reason, "is_error": is_error,
        })).action;
        assert!(matches!(action, Some(Action::End { reason, detail: None }) if reason == expected));
    }
}

#[test]
fn sparse_multi_block_envelopes_match_streamed_content() {
    let turn = replay(&mut Translator::default(), "sparse-envelope.ndjson");
    assert_eq!(turn.text(), "Already streamed. Extra block.");
}

#[test]
fn a_background_agent_stays_running_until_its_task_notification() {
    let turn = replay(&mut Translator::default(), "background-subagent.ndjson");
    let mut before_reply = true;
    let mut statuses = Vec::new();
    for event in turn.events {
        match event {
            ThreadEvent::MessageChunk { .. } => before_reply = false,
            ThreadEvent::Subagent { status, .. } => statuses.push((status, before_reply)),
            _ => {}
        }
    }
    assert_eq!(
        statuses,
        [
            (SubagentStatus::Started, true),
            (SubagentStatus::Running, true),
            (SubagentStatus::Completed, false),
        ]
    );
}

#[test]
fn native_timelines_keep_interleaved_items_and_lifecycle_separate() {
    use avcode_events::NativeSubagentItem;

    let turn = replay(&mut Translator::default(), "native-timelines.ndjson");
    assert_eq!(turn.text(), "Parent answer.");
    assert_eq!(turn.ended, Some((StopReason::Completed, None)));
    for (child, expected) in [
        ("alpha", "Child answer."),
        ("early", "Early output."),
        ("nested", "Nested answer."),
    ] {
        let text: String = turn
            .events
            .iter()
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
    assert!(turn.events.iter().any(|event| matches!(event,
        ThreadEvent::Subagent { id, parent: Some(parent), tool_call: Some(call), .. }
        if id == "nested" && parent == "alpha" && call.0 == "nested")));
    for (child, status) in [
        ("alpha", SubagentStatus::Completed),
        ("early", SubagentStatus::Failed),
    ] {
        assert!(turn.events.iter().any(|event| matches!(event,
            ThreadEvent::Subagent { id, status: actual, .. } if id == child && actual == &status)));
    }
    assert!(turn.events.iter().any(|event| matches!(event,
        ThreadEvent::NativeSubagentEntry { id, item: NativeSubagentItem::ToolCallUpdate(update), .. }
        if id == "alpha" && update.id.0 == "child-tool" && update.status == Some(ToolStatus::Completed))));
    assert!(turn.events.iter().any(|event| matches!(event,
        ThreadEvent::NativeSubagentEntry { id, item: NativeSubagentItem::ToolCallUpdate(update), .. }
        if id == "nested" && update.id.0 == "nested-read" && update.status == Some(ToolStatus::Completed))));
    assert!(
        turn.notices
            .contains(&Notice::MissingData("child conversation frame"))
    );
    assert_eq!(
        turn.permissions[0].details().subagent.as_deref(),
        Some("alpha")
    );
}

mod edge;

#[test]
fn a_reannounced_native_claude_tool_replaces_its_input() {
    use avcode_events::NativeSubagentItem;

    let trace = replay(&mut Translator::default(), "reused-tool.ndjson");
    let calls: Vec<_> = trace
        .events
        .iter()
        .filter_map(|event| match event {
            ThreadEvent::NativeSubagentEntry {
                id,
                item: NativeSubagentItem::ToolCall(call),
                ..
            } if id == "parent" => call.raw_input.as_deref(),
            _ => None,
        })
        .collect();
    assert_eq!(
        calls,
        [
            r#"{"command":"printf old"}"#,
            r#"{"command":"printf replacement"}"#
        ]
    );
}
