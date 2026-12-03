use super::*;

fn gap_notice(translator: &mut Translator, method: &str, params: Value) -> Translation {
    translator.translate(Message::Notification {
        method: method.into(),
        params,
    })
}

#[test]
fn gap_default_rate_limits_do_not_borrow_windows_from_another_bucket() {
    let mut t = Translator::new("root".into(), "turn".into());
    let push = |t: &mut Translator, rate_limits| {
        gap_notice(
            t,
            "account/rateLimits/updated",
            json!({"rateLimits":rate_limits}),
        )
    };
    assert_eq!(
        push(
            &mut t,
            json!({"limitId":"codex","primary":{"usedPercent":30}})
        )
        .events
        .len(),
        1
    );
    assert!(
        push(
            &mut t,
            json!({"limitId":"other","normalModelSlug":"other","secondary":{"usedPercent":95}})
        )
        .events
        .is_empty()
    );
    let next = push(&mut t, json!({"secondary":{"usedPercent":20}}));
    assert!(
        matches!(next.events.as_slice(), [ThreadEvent::UsageLimits(limits)]
            if limits.primary.is_none() && limits.secondary.as_ref().and_then(|window| window.used_percent) == Some(20.0))
    );
    for turn in [&mut t, &mut Translator::new("root".into(), "later".into())] {
        let empty = push(turn, json!({"limitId":"codex"}));
        assert_eq!(
            empty.events,
            [ThreadEvent::UsageLimits(UsageLimits::default())]
        );
    }
}

#[test]
fn gap_owned_mcp_progress_updates_the_existing_tool() {
    let mut t = Translator::new("root".into(), "turn".into());
    gap_notice(
        &mut t,
        "item/started",
        json!({"threadId":"root","turnId":"turn","item":{"id":"mcp","type":"mcpToolCall","status":"inProgress"}}),
    );
    let params =
        json!({"threadId":"root","turnId":"turn","itemId":"mcp","message":"Still checking"});
    let update = gap_notice(&mut t, "item/mcpToolCall/progress", params.clone());
    let repeated = gap_notice(&mut t, "item/mcpToolCall/progress", params);
    assert_eq!(update.events, repeated.events);
    assert!(matches!(
        update.events.as_slice(), [ThreadEvent::ToolCallUpdate(update)]
            if update.id.0.ends_with("mcp") && update.progress.as_deref() == Some("Still checking")
                && update.content.is_none()
    ));
    assert!(
        gap_notice(
            &mut t,
            "item/mcpToolCall/progress",
            json!({"threadId":"root","turnId":"turn","itemId":"foreign","message":"ignore"})
        )
        .events
        .is_empty()
    );
}

#[test]
fn gap_anchored_interruption_closes_a_native_subagent() {
    let mut t = Translator::new("root".into(), "turn".into());
    for kind in ["started", "interacted", "interrupted"] {
        let out = gap_notice(
            &mut t,
            "item/completed",
            json!({"threadId":"root","turnId":"turn","item":{"id":kind,"type":"subAgentActivity","agentThreadId":"child","kind":kind}}),
        );
        if kind == "interacted" {
            assert!(out.events.is_empty());
            assert!(out.notice.is_none());
        }
        if kind == "interrupted" {
            assert!(
                matches!(out.events.as_slice(), [ThreadEvent::Subagent { id, status: avcode_events::SubagentStatus::Cancelled, .. }] if id == "child")
            );
        }
    }
}

#[test]
fn gap_legacy_and_snapshot_compaction_reconcile_to_one_entry() {
    let mut t = Translator::new("root".into(), "turn".into());
    let marker = gap_notice(
        &mut t,
        "thread/compacted",
        json!({"threadId":"root","turnId":"turn"}),
    );
    assert!(
        matches!(marker.events.as_slice(), [ThreadEvent::ToolCall(call)] if call.title == "Compact context")
    );
    let snapshot = json!({"threadId":"root","turn":{"id":"turn","status":"completed","items":[{"type":"contextCompaction","id":"compact"}]}});
    let end = gap_notice(&mut t, "turn/completed", snapshot.clone());
    assert!(
        !end.events
            .iter()
            .any(|event| matches!(event, ThreadEvent::ToolCall(_)))
    );
    let alone = gap_notice(
        &mut Translator::new("root".into(), "turn".into()),
        "turn/completed",
        snapshot,
    );
    assert!(
        matches!(alone.events.as_slice(), [ThreadEvent::ToolCall(call)] if call.status == ToolStatus::Completed)
    );
}

#[test]
fn gap_blocking_hook_explains_the_stop_without_printing_raw_context() {
    let mut t = Translator::new("root".into(), "turn".into());
    let out = gap_notice(
        &mut t,
        "hook/completed",
        json!({"threadId":"root","turnId":"turn","run":{"id":"hook","eventName":"userPromptSubmit","status":"blocked","statusMessage":"PRIVATE","entries":[{"kind":"context","text":"SECRET"}]}}),
    );
    assert!(
        matches!(out.events.as_slice(), [ThreadEvent::ToolCall(call)] if call.title.contains("blocked"))
    );
    let encoded = serde_json::to_string(&out.events).unwrap();
    assert!(!encoded.contains("PRIVATE") && !encoded.contains("SECRET"));
}

#[test]
fn gap_retired_turn_routes_owned_command_output() {
    let mut t = Translator::new("root".into(), "turn".into());
    gap_notice(
        &mut t,
        "item/started",
        json!({"threadId":"root","turnId":"turn","item":{"id":"cmd","type":"commandExecution","processId":"p","status":"inProgress"}}),
    );
    let mut retired = t.retire();
    let late = retired.late_notification(
        "item/commandExecution/outputDelta",
        &json!({"threadId":"root","turnId":"turn","itemId":"cmd","delta":"late"}),
    );
    assert!(late.is_some_and(|events| events.iter().any(
        |event| matches!(event, ThreadEvent::ToolCallUpdate(update) if update.id.0.ends_with("cmd"))
    )));
}

#[test]
fn gap_completed_async_question_is_offerable() {
    let mut t = Translator::new("root".into(), "turn".into());
    let out = gap_notice(
        &mut t,
        "item/completed",
        json!({"threadId":"root","turnId":"turn","item":{"id":"ask","type":"agentMessage","delivery":"async","text":"Where?","questions":[{"title":"Where?","options":["Local","Remote"],"mode":"singleSelect"}]}}),
    );
    assert_eq!(out.async_questions.len(), 1);
}
