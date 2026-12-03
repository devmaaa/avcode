use super::*;

#[test]
fn saved_record_kinds_use_the_wire_translator_when_applicable() {
    let cases = [
        (
            json!({"type":"custom-title","customTitle":"Sample"}),
            "custom-title",
            0,
        ),
        (
            json!({"type":"future-record","value":"sample"}),
            "unknown kind",
            0,
        ),
        (
            json!({"type":"user","isMeta":true,"message":{"content":"Context"}}),
            "user",
            0,
        ),
        (
            json!({"type":"user","isCompactSummary":true,"message":{"content":"Summary"}}),
            "user",
            0,
        ),
        (
            json!({"type":"user","message":{"role":"user","content":"Review this."}}),
            "user",
            1,
        ),
        (
            json!({"type":"assistant","uuid":"a","message":{"id":"m","content":[
            {"type":"text","text":"Updated."}],"stop_reason":"end_turn"}}),
            "assistant",
            2,
        ),
        (
            json!({"type":"system","uuid":"b","subtype":"compact_boundary",
            "compactMetadata":{"preTokens":90,"postTokens":30}}),
            "system",
            1,
        ),
    ];
    let mut converter = Converter::default();
    for (row, name, count) in cases {
        let (kind, events) = converter.record(row);
        assert_eq!((kind, events.len()), (name, count));
        if name == "system" {
            assert!(matches!(&events[..], [Event::Thread(event)]
                if matches!(event.as_ref(), ThreadEvent::ToolCall(call)
                    if call.title == "Compact context" && !call.content.is_empty())));
        }
    }
    assert!(matches!(
        &converter.finish()[..],
        [Event::Thread(event)] if matches!(event.as_ref(), ThreadEvent::TurnEnd {
            reason: StopReason::Completed,
            ..
        })
    ));
}

#[test]
fn user_tool_results_settle_the_translated_call_without_opening_a_turn() {
    let mut converter = Converter::default();
    let (_, opening) = converter.record(json!({"type":"user","message":{"content":[
        {"type":"image"},{"type":"text","text":"Look here."}]}}));
    assert!(matches!(&opening[..], [Event::Open(text)] if text == "Look here."));
    let (_, tool) = converter.record(json!({"type":"assistant","message":{"id":"m","content":[
        {"type":"tool_use","id":"t","name":"Read","input":{"file_path":"demo.rs"}}]}}));
    assert!(tool.iter().any(|event| matches!(event, Event::Thread(event)
                if matches!(event.as_ref(), ThreadEvent::ToolCall(_)))));
    let (_, result) = converter.record(json!({"type":"user","message":{"content":[
        {"type":"tool_result","tool_use_id":"t","content":"Example."}]}}));
    assert!(result.iter().any(|event| matches!(event,
        Event::Thread(event) if matches!(event.as_ref(),
            ThreadEvent::ToolCallUpdate(update) if update.id.0 == "t"))));
    assert_eq!(converter.records.prompts, 1);
}
