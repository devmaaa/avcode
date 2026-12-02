use avcode_events::{ToolCallId, ToolStatus};

use super::*;

#[test]
fn raw_omissions_preserve_each_content_update_shape() {
    let id = ToolCallId::new("tool");
    let result = vec![ToolCallContent::Text {
        text: "Result".into(),
    }];
    for content in [None, Some(vec![]), Some(result)] {
        for (text, omitted) in [
            ("short".to_owned(), None),
            ("\n".repeat(40_000), Some(80_002)),
        ] {
            let mut update = ToolCallUpdate::new(id.clone()).status(ToolStatus::Completed);
            update.content.clone_from(&content);
            update.raw_input = Some(text.clone());
            update.raw_output = Some(r#"{"new":"result"}"#.into());
            let entry = ThreadLogEntry {
                seq: Seq(2),
                time_ms: 0,
                event: ThreadEvent::ToolCallUpdate(update),
            };
            let preview = preview_tool_entry(&entry);
            let ThreadEvent::ToolCallUpdate(preview) = &preview.event else {
                panic!("expected a tool update");
            };
            assert_eq!(preview.content, content);
            assert_eq!(preview.payload.raw_input_bytes, omitted);
            assert_eq!(preview.raw_input, omitted.is_none().then_some(text));
            assert_eq!(preview.raw_output.as_deref(), Some(r#"{"new":"result"}"#));
        }
    }
}

#[test]
fn only_omissions_that_can_be_reviewed_keep_originals() {
    for (input, output, expected_link) in [
        (0, 100_000, false),
        (100_000, 0, true),
        (REVIEW_BYTES as usize, 0, false),
    ] {
        let mut update = ToolCallUpdate::new(ToolCallId::new("edit"));
        update.raw_input = (input > 0).then(|| "x".repeat(input));
        update.raw_output = (output > 0).then(|| "y".repeat(output));
        let entry = ThreadLogEntry {
            seq: Seq(2),
            time_ms: 1,
            event: ThreadEvent::ToolCallUpdate(update),
        };
        let (preview, original) = prepare_tool_entry(&entry);
        let ThreadEvent::ToolCallUpdate(preview) = preview.unwrap().event else {
            panic!("expected a preview");
        };
        assert_eq!(preview.payload.raw_input_at.is_some(), expected_link);
        assert_eq!(original.is_some(), expected_link);
        if let Some(original) = original {
            assert!(original.len() <= REVIEW_BYTES as usize);
            let review = tool_review(serde_json::from_str(&original).unwrap());
            assert_eq!(review.raw_input, Some("x".repeat(input)));
        }
    }
}

#[test]
fn permission_originals_belong_to_the_source_call_scope_and_sequence() {
    let seq = Seq(7);
    let input = "x".repeat(TOOL_INLINE_BYTES as usize);
    let mut call = ToolCall::new(
        ToolCallId::new("call"),
        "Prepared input",
        avcode_events::ToolKind::Execute,
    );
    call.raw_input = Some(input);
    let original = ThreadEvent::ToolCall(call.clone());
    let source = ThreadLogEntry {
        seq,
        time_ms: 0,
        event: original.clone(),
    };
    let preview = preview_tool_entry(&source).into_owned();
    assert!(permission_original_required(&preview));
    assert!(permission_original_matches(&preview, &original));

    let native = ThreadEvent::NativeSubagentEntry {
        id: "other owner".into(),
        item: NativeSubagentItem::ToolCall(call.clone()),
        owning_turn_start: Some(Seq::FIRST),
    };
    assert!(!permission_original_matches(&preview, &native));
    call.id = ToolCallId::new("other call");
    assert!(!permission_original_matches(
        &preview,
        &ThreadEvent::ToolCall(call)
    ));

    let wrong_sequence = ThreadLogEntry {
        seq: seq.next(),
        ..preview
    };
    assert!(!permission_original_matches(&wrong_sequence, &original));
}
