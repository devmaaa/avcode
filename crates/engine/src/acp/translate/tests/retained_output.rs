use super::*;
use avcode_events::{NativeSubagentItem, ToolOutputRetention};

#[test]
fn capped_native_terminal_retains_the_same_output_on_stop_as_on_settlement() {
    let output: String = (0..1024)
        .map(|i| format!("{i:04} {}\n", "🦀".repeat(255)))
        .collect();
    let mut children = native::Subagents::default();
    let mut root = Translator::default();
    children.update("root", &json!({
        "sessionId":"root",
        "update":{"sessionUpdate":"subagent_update","sessionId":"child","state":{"state":"running"}}
    }));
    let mut capped = false;
    for len in (4096..output.len()).step_by(4096).chain([output.len()]) {
        let len = output.floor_char_boundary(len);
        let update = json!({
            "sessionUpdate":"tool_call_update","toolCallId":"cmd","kind":"execute",
            "status":"in_progress","rawOutput":{"combinedOutput": &output[..len]}
        });
        root.translate(&update);
        let result = children.update(
            "root",
            &json!({
                "sessionId":"child",
                "update": update
            }),
        );
        capped |= result.events.iter().any(|event| {
            matches!(event,
            ThreadEvent::NativeSubagentEntry { item: NativeSubagentItem::ToolCallUpdate(tool), .. }
            if matches!(tool.retention, Some(ToolOutputRetention::Terminal(_))))
        });
    }
    assert!(capped);
    let end = children.update("root", &json!({
        "sessionId":"root",
        "update":{"sessionUpdate":"subagent_update","sessionId":"child","state":{"state":"idle","stopReason":"cancelled"}}
    }));
    let content = end
        .events
        .iter()
        .find_map(|event| match event {
            ThreadEvent::NativeSubagentEntry {
                id,
                item: NativeSubagentItem::ToolCallUpdate(update),
                ..
            } if id == "child" && update.status == Some(ToolStatus::Stopped) => {
                update.content.as_deref()
            }
            _ => None,
        })
        .expect("the stopped child command must have retained output");
    let [
        ToolCallContent::Terminal { output: head, .. },
        ToolCallContent::TerminalOmitted { omitted_bytes },
        ToolCallContent::Terminal { output: tail, .. },
    ] = content
    else {
        panic!("the stopped command must show its head, omission and tail");
    };
    assert!(output.starts_with(head));
    assert!(output.ends_with(tail));
    assert_eq!(
        head.len() + *omitted_bytes as usize + tail.len(),
        output.len()
    );
    let settled = root.settle_tool_output(None);
    let [ThreadEvent::ToolCallUpdate(update)] = &settled[..] else {
        panic!("the root command must save the same output before turn settlement");
    };
    assert_eq!(update.content.as_deref(), Some(content));
}

#[test]
fn each_acp_permission_gets_the_latest_exact_replacement() {
    let mut translator = Translator::default();
    translator.translate(&json!({"sessionUpdate":"tool_call","toolCallId":"edit",
        "kind":"edit","status":"in_progress","title":"Edit files"}));
    for mark in ["first", "second"] {
        let mut expected = String::new();
        for step in 0..3 {
            expected = format!("{mark} {step} 🦀\r\n{}", "let value = 1;\n".repeat(42_000));
            let (update, _) = translator.translate(&json!({"sessionUpdate":"tool_call_update",
                "toolCallId":"edit","content":[{"type":"diff","path":"edit.rs","oldText":"before","newText":expected}],
                "rawInput":{"path":"edit.rs","replacement":expected}
            }));
            let Some(Update::Event(ThreadEvent::ToolCallUpdate(update))) = update else {
                panic!("no deferred replacement");
            };
            assert!(update.content.is_none());
            assert!(matches!(
                update.retention,
                Some(ToolOutputRetention::Edit(_))
            ));
        }
        let (event, _, _) = translator.permission_tool(&mut Shape::default(),
            &json!({"toolCallId":"edit","status":"in_progress","locations":[{"path":"edit.rs"}]}))
            .unwrap();
        let ThreadEvent::ToolCallUpdate(version) = event else {
            panic!("the permission must name the latest replacement");
        };
        let content = version.content.unwrap();
        let [ToolCallContent::Diff(diff)] = &content[..] else {
            panic!("the permission must carry its diff");
        };
        assert_eq!(diff.new_text.as_bytes(), expected.as_bytes());
        assert_eq!(
            version.raw_input.unwrap(),
            json!({"path":"edit.rs","replacement":expected}).to_string()
        );
    }
}
