use avcode_events::{PlanEntryPriority, PlanEntryStatus, ToolCallContent, ToolKind, ToolStatus};

use serde_json::json;

use super::*;

mod retained_output;

#[test]
fn native_timelines_require_an_announcement_and_preserve_child_state() {
    use avcode_events::{NativeSubagentItem, SubagentStatus};

    let recording = include_str!("../../../tests/recorded-sessions/acp/native-timelines.ndjson");
    let mut native = native::Subagents::default();
    let mut events = Vec::new();
    let mut drift = 0;
    for line in recording.lines().filter(|line| !line.starts_with('#')) {
        let frame: Value = serde_json::from_str(line).unwrap();
        if frame["method"] != "session/update"
            || frame["params"]["sessionId"] == "acp-thread"
                && frame["params"]["update"]["sessionUpdate"] != "subagent_update"
        {
            continue;
        }
        let result = native.update("acp-thread", &frame["params"]);
        events.extend(result.events);
        drift += usize::from(result.drift);
    }
    assert_eq!(drift, 3);
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, ThreadEvent::Subagent { id, .. } if id == "hidden" || id == "partial"))
    );
    for (child, status) in [
        ("alpha", SubagentStatus::Completed),
        ("beta", SubagentStatus::Failed),
        ("nested", SubagentStatus::Cancelled),
    ] {
        assert!(events.iter().any(|event| matches!(event,
            ThreadEvent::Subagent { id, status: actual, .. } if id == child && actual == &status)));
    }
    assert!(events.iter().any(|event| matches!(event,
        ThreadEvent::Subagent { id, parent: Some(parent), .. } if id == "nested" && parent == "alpha")));
    assert!(events.iter().any(|event| matches!(event,
        ThreadEvent::NativeSubagentEntry { id, item: NativeSubagentItem::Plan { .. }, .. } if id == "nested")));
    assert!(events.iter().any(|event| matches!(event,
        ThreadEvent::NativeSubagentEntry { id, item: NativeSubagentItem::ToolCallUpdate(update), .. }
        if id == "alpha" && update.status == Some(ToolStatus::Completed))));
}
use crate::acp::protocol::{Frame, frame};

const TURN: &str = include_str!("../../../tests/recorded-sessions/acp/turn.ndjson");
const DRIFT: &str = include_str!("../../../tests/recorded-sessions/acp/protocol-drift.ndjson");
const NATIVE_TOOLS: &str = include_str!("../../../tests/recorded-sessions/acp/native-tools.ndjson");

fn translated(recording: &str) -> (Vec<ThreadEvent>, usize) {
    let mut translator = Translator::default();
    let mut events = Vec::new();
    let mut drift = 0;
    for line in recording.lines().filter(|line| !line.starts_with('#')) {
        let Ok(value) = serde_json::from_str(line) else {
            continue;
        };
        if let Some(Frame::Notification {
            method: protocol::UPDATE,
            params,
        }) = frame(&value)
        {
            let (update, unexpected) = translator.translate(&params["update"]);
            drift += usize::from(unexpected);
            match update {
                Some(Update::Event(event)) => events.push(event),
                Some(Update::Addressed { item, chunk }) => events.extend([item, chunk]),
                _ => {}
            }
        }
    }
    (events, drift)
}

#[test]
fn text_plan_and_usage_translate_without_a_process() {
    let (events, drift) = translated(TURN);
    assert_eq!(drift, 0);
    assert_eq!(events.len(), 9);
    assert_eq!(
        events[0],
        ThreadEvent::ThoughtChunk {
            text: "Let me check.".into()
        }
    );
    assert_eq!(
        events[1],
        ThreadEvent::Plan {
            entries: vec![PlanEntry {
                content: "Update the greeting".into(),
                priority: PlanEntryPriority::High,
                status: PlanEntryStatus::InProgress,
            }]
        }
    );
    assert_eq!(
        events[6],
        ThreadEvent::Usage(Usage {
            context_used: Some(22),
            context_size: Some(1024),
            ..Usage::default()
        })
    );
    assert_eq!(
        events[7],
        ThreadEvent::MessageChunk {
            text: "Hello, ".into()
        }
    );
    assert_eq!(
        events[8],
        ThreadEvent::MessageChunk {
            text: "world.".into()
        }
    );
}

#[test]
fn tool_diffs_and_inline_terminal_output_translate_without_a_process() {
    let (events, _) = translated(TURN);
    let ThreadEvent::ToolCall(edit) = &events[2] else {
        panic!("expected edit tool")
    };
    assert_eq!(edit.kind, ToolKind::Edit);
    assert_eq!(edit.status, ToolStatus::Pending);
    assert_eq!(edit.locations[0].line, Some(1));
    assert_eq!(
        edit.raw_input.as_deref(),
        Some(r#"{"path":"/project/greeting.txt"}"#)
    );
    let ThreadEvent::ToolCallUpdate(edit) = &events[3] else {
        panic!("expected edit result")
    };
    assert_eq!(edit.status, Some(ToolStatus::Completed));
    assert_eq!(edit.raw_output.as_deref(), Some(r#"{"success":true}"#));
    assert!(
        matches!(edit.content.as_deref(), Some([ToolCallContent::Diff(diff)])
        if diff.path == "/project/greeting.txt" && diff.old_text.as_deref() == Some("before") && diff.new_text == "after")
    );
    let ThreadEvent::ToolCallUpdate(exec) = &events[5] else {
        panic!("expected terminal result")
    };
    assert_eq!(
        exec.content.as_deref(),
        Some(
            [
                ToolCallContent::Terminal {
                    exit_code: None,
                    output: "hello\n".into()
                },
                ToolCallContent::Text {
                    text: "Done.".into()
                },
            ]
            .as_slice()
        ),
    );
}

#[test]
fn unknown_update_fields_and_variants_leave_later_chunks_intact() {
    let (events, drift) = translated(DRIFT);
    assert_eq!(drift, 2);
    assert_eq!(
        events,
        [ThreadEvent::MessageChunk {
            text: "Still reading.".into()
        }]
    );
}

#[test]
fn null_tool_fields_leave_the_earlier_input_output_and_scope_intact() {
    let recording = include_str!("../../../tests/recorded-sessions/acp/null-tool-fields.ndjson");
    let mut translator = Translator::default();
    let mut updates = recording
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| serde_json::from_str::<Value>(line).expect("a protocol line"));
    let start = updates.next().expect("started tool");
    translator.translate(&start["params"]["update"]);
    let next = updates.next().expect("tool update");
    let (update, drift) = translator.translate(&next["params"]["update"]);
    assert!(!drift);
    let Some(Update::Event(ThreadEvent::ToolCallUpdate(update))) = update else {
        panic!("expected tool update");
    };
    assert!(update.raw_input.is_none());
    assert!(update.raw_output.is_none());
    assert!(update.title.is_none());
    assert_eq!(
        translator.tools[&update.id].permission.paths,
        ["/project/greeting.txt"]
    );
}

#[test]
fn a_completed_native_command_is_materialized_once_and_keeps_its_exit_status() {
    let (events, drift) = translated(NATIVE_TOOLS);
    assert_eq!(drift, 0);
    let ThreadEvent::ToolCall(command) = &events[0] else {
        panic!("the first update must materialize the command row")
    };
    assert_eq!(command.title, "test -f sample.txt");
    assert_eq!(command.kind, ToolKind::Execute);
    assert_eq!(command.status, ToolStatus::Completed);
    assert_eq!(
        command.content,
        [
            ToolCallContent::Terminal {
                exit_code: Some(1),
                output: "Missing\n".into()
            },
            ToolCallContent::Text {
                text: "Exit code: 1".into()
            },
        ]
    );
    let ThreadEvent::ToolCallUpdate(late_start) = &events[1] else {
        panic!("a delayed start must patch the existing tool row")
    };
    assert_eq!(late_start.id, command.id);
    assert_eq!(late_start.title.as_deref(), Some(command.title.as_str()));
    assert_eq!(late_start.status, None);
    assert_eq!(late_start.content, None);
}

#[test]
fn native_command_output_keeps_a_utf8_tail_when_the_exit_arrives_separately() {
    let recording =
        include_str!("../../../tests/recorded-sessions/acp/native-command-sparse.ndjson");
    let recording = recording.replace("EARLIER_OUTPUT", &"🦀".repeat(20_000));
    let (events, drift) = translated(&recording);
    assert_eq!(drift, 0);
    let [
        ThreadEvent::ToolCall(command),
        ThreadEvent::ToolCallUpdate(update),
    ] = events.as_slice()
    else {
        panic!("expected a command and its completion");
    };
    let [
        ToolCallContent::TerminalOmitted { omitted_bytes },
        ToolCallContent::Terminal { output, .. },
    ] = command.content.as_slice()
    else {
        panic!("expected a typed omission and a terminal output");
    };
    let omitted = ("🦀".repeat(20_000) + "\nFinal line.\n").len() - output.len();
    assert_eq!(*omitted_bytes, omitted as u64);
    assert!(output.ends_with("\nFinal line.\n"));
    assert!(output.len() < 9_000);

    assert_eq!(update.status, Some(ToolStatus::Completed));
    assert_eq!(
        update.content.as_deref().unwrap(),
        &[
            ToolCallContent::TerminalOmitted {
                omitted_bytes: omitted as u64
            },
            ToolCallContent::Terminal {
                exit_code: Some(3),
                output: output.clone()
            },
            ToolCallContent::Text {
                text: "Exit code: 3".into()
            }
        ]
    );
}

#[test]
fn native_checklist_snapshots_update_and_clear_the_plan() {
    let (events, _) = translated(NATIVE_TOOLS);
    let status = |event: &ThreadEvent| match event {
        ThreadEvent::Plan { entries } => {
            entries.iter().map(|entry| entry.status).collect::<Vec<_>>()
        }
        _ => panic!("expected a plan, got {event:?}"),
    };
    let plans = &events[2..];
    assert_eq!(plans.len(), 3);
    assert_eq!(
        status(&plans[0]),
        [PlanEntryStatus::InProgress, PlanEntryStatus::Pending]
    );
    assert_eq!(
        status(&plans[1]),
        [PlanEntryStatus::Completed, PlanEntryStatus::InProgress]
    );
    assert!(status(&plans[2]).is_empty());
}

#[test]
fn terminal_references_get_a_visible_fallback_and_inline_output_stays_readable() {
    let mut translator = Translator::default();
    for (name, content, expected) in [
        (
            "reference",
            serde_json::json!({"type":"terminal","terminalId":"term"}),
            ToolCallContent::Text {
                text: "Terminal output is unavailable in avcode.".into(),
            },
        ),
        (
            "inline",
            serde_json::json!({"type":"content","content":{"type":"text","text":"inline"}}),
            ToolCallContent::Text {
                text: "inline".into(),
            },
        ),
        (
            "delete",
            serde_json::json!({"type":"diff","path":"old","oldText":"before","newText":""}),
            ToolCallContent::Diff(avcode_events::Diff {
                operation: Some(avcode_events::DiffOperation::Replacement),
                unified_patch: None,
                path: "old".into(),
                old_text: Some("before".into()),
                new_text: String::new(),
            }),
        ),
    ] {
        let (event, drift) = translator.translate(&serde_json::json!({
            "sessionUpdate":"tool_call","toolCallId":name,"status":"completed","content":[content]
        }));
        assert!(!drift);
        let Some(Update::Event(ThreadEvent::ToolCall(call))) = event else {
            panic!("missing {name} tool call")
        };
        assert_eq!(call.content, [expected], "{name}");
    }
}

#[test]
fn an_unreadable_acp_diff_is_visible_as_unknown_on_the_permission_tool() {
    // Schema-built ToolCallUpdate with one readable part and one malformed diff.
    let call = serde_json::json!({
        "toolCallId":"edit",
        "kind":"edit",
        "locations":[{"path":"/project/edit"}],
        "content":[
            {"type":"diff","path":"/project/edit","oldText":"old","newText":"new"},
            {"type":"diff","path":"/project/other","oldText":"old","newText":17}
        ]
    });
    let mut translator = Translator::default();
    let mut shape = Shape::default();
    let (event, _, _) = translator.permission_tool(&mut shape, &call).unwrap();
    let ThreadEvent::ToolCall(tool) = event else {
        panic!("expected the permission's named tool");
    };
    assert!(shape.drift);
    assert!(
        matches!(tool.content.as_slice(),
            [ToolCallContent::Diff(diff), ToolCallContent::Unknown]
            if diff.path == "/project/edit"
        ),
        "permission review must retain the unreadable part's presence"
    );
}

#[test]
fn permission_for_a_reannounced_acp_call_keeps_the_new_diff() {
    let mut translator = Translator::default();
    let mut shape = Shape::default();
    let call = |status, new_text| {
        serde_json::json!({
            "sessionUpdate": "tool_call", "toolCallId": "reused", "kind": "edit",
            "status": status, "content": [{
                "type": "diff", "path": "notes.txt", "oldText": "", "newText": new_text
            }]
        })
    };
    translator.tool_update(&mut shape, &call("completed", "old"));
    let (event, _, _) = translator
        .permission_tool(&mut shape, &call("pending", "replacement"))
        .unwrap();
    assert!(matches!(event, ThreadEvent::ToolCall(call)
        if matches!(&call.content[..], [ToolCallContent::Diff(diff)] if diff.new_text == "replacement")));
}

#[test]
fn a_second_announcement_replaces_even_an_unfinished_acp_call() {
    let mut translator = Translator::default();
    let mut shape = Shape::default();
    let first = serde_json::json!({
        "sessionUpdate": "tool_call", "toolCallId": "reused", "kind": "edit",
        "status": "in_progress", "locations": [{"path": "old.txt"}]
    });
    let second = serde_json::json!({
        "sessionUpdate": "tool_call", "toolCallId": "reused", "status": "pending",
        "title": "Read the replacement"
    });
    assert!(matches!(
        translator.tool_update(&mut shape, &first),
        Some(Update::Event(ThreadEvent::ToolCall(_)))
    ));
    let (event, _, details) = translator.permission_tool(&mut shape, &second).unwrap();
    assert!(matches!(event, ThreadEvent::ToolCall(call)
        if call.title == "Read the replacement" && call.locations.is_empty()));
    assert!(details.paths.is_empty());
}

#[test]
fn gap_distinct_acp_message_ids_open_distinct_items() {
    let (events, _) = translated(
        r#"
{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","messageId":"first","content":{"type":"text","text":"One"}}}}
{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","messageId":"second","content":{"type":"text","text":"Two"}}}}
{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_thought_chunk","messageId":"reason","content":{"type":"text","text":"Think"}}}}
"#,
    );
    assert_eq!(
        events,
        [
            ThreadEvent::MessageItem { id: "first".into() },
            ThreadEvent::MessageChunk { text: "One".into() },
            ThreadEvent::MessageItem {
                id: "second".into()
            },
            ThreadEvent::MessageChunk { text: "Two".into() },
            ThreadEvent::ThoughtItem {
                id: "reason".into()
            },
            ThreadEvent::ThoughtChunk {
                text: "Think".into()
            },
        ]
    );
}

#[test]
fn gap_compaction_has_a_persistent_row_and_summary() {
    let (events, _) = translated(
        r#"
{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"compaction_update","compactionId":"c","status":"in_progress"}}}
{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"compaction_summary_chunk","compactionId":"c","content":{"type":"text","text":"Retained context"}}}}
{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"compaction_update","compactionId":"c","status":"completed"}}}
"#,
    );
    assert!(matches!(&events[..], [
        ThreadEvent::ToolCall(start),
        ThreadEvent::ToolCallUpdate(chunk),
        ThreadEvent::ToolCallUpdate(done),
    ] if start.id == chunk.id && start.id == done.id
        && done.status == Some(ToolStatus::Completed)
        && chunk.content.as_deref() == Some(&[ToolCallContent::Text { text: "Retained context".into() }])));
}

#[test]
fn gap_unanchored_replacement_is_distinct_from_a_file_diff() {
    let (events, _) = translated(
        r#"
{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"tool_call","toolCallId":"replace","title":"Replace","kind":"edit","status":"completed","locations":[{"path":"/repo/file","line":200}],"content":[{"type":"diff","path":"/repo/file","oldText":"old","newText":"new"}]}}}
"#,
    );
    let [ThreadEvent::ToolCall(call)] = &events[..] else {
        panic!("expected one tool call")
    };
    let content = serde_json::to_value(&call.content[0]).unwrap();
    assert_eq!(content["operation"]["type"], "replacement");
}

#[test]
fn cumulative_command_updates_save_only_the_new_suffix() {
    let changes = [
        json!({"sessionUpdate":"tool_call","toolCallId":"cmd","kind":"execute","status":"in_progress"}),
        json!({"sessionUpdate":"tool_call_update","toolCallId":"cmd","status":"in_progress","rawOutput":{"combinedOutput":"first"}}),
        json!({"sessionUpdate":"tool_call_update","toolCallId":"cmd","status":"in_progress","rawOutput":{"combinedOutput":"first second"}}),
        json!({"sessionUpdate":"tool_call_update","toolCallId":"cmd","status":"in_progress","rawOutput":{"combinedOutput":"first second"}}),
        json!({"sessionUpdate":"tool_call_update","toolCallId":"cmd","status":"completed","rawOutput":{"exitCode":0}}),
    ];
    let mut translator = Translator::default();
    let events: Vec<_> = changes
        .iter()
        .filter_map(|change| match translator.translate(change).0 {
            Some(Update::Event(event)) => Some(event),
            _ => None,
        })
        .collect();
    let [
        ThreadEvent::ToolCall(call),
        ThreadEvent::ToolCallUpdate(first),
        ThreadEvent::ToolCallUpdate(second),
        ThreadEvent::ToolCallUpdate(done),
    ] = events.as_slice()
    else {
        panic!("expected one call, two increments and completion");
    };
    assert_eq!(first.terminal_patch.as_ref().unwrap().text, "first");
    assert_eq!(second.terminal_patch.as_ref().unwrap().text, " second");
    assert!(second.raw_output.is_none());
    let mut call = call.clone();
    call.apply(first);
    call.apply(second);
    assert_eq!(
        call.content,
        [ToolCallContent::Terminal {
            output: "first second".into(),
            exit_code: None
        }]
    );
    call.apply(done);
    assert!(call.content.contains(&ToolCallContent::Terminal {
        output: "first second".into(),
        exit_code: Some(0)
    }));
}
