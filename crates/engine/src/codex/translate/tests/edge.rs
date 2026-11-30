use super::*;

#[test]
fn explains_an_async_question_once_without_treating_it_as_the_answer() {
    let trace = replay(
        include_str!("../../../../tests/recorded-sessions/codex/async-question.ndjson"),
        "turn-1",
    );
    assert_eq!(answer(&trace), "");
    assert_eq!(stop(&trace), (StopReason::Completed, Failure::Other));
    let cards: Vec<_> = events(&trace)
        .filter_map(|event| match event {
            ThreadEvent::ToolCall(call) => Some(call),
            _ => None,
        })
        .collect();
    let [card] = cards.as_slice() else {
        panic!("expected one card for the question");
    };
    let content = serde_json::to_string(&card.content).unwrap();
    assert!(content.contains("Which branch should I use?"));
    assert!(content.contains("Choices include main, dev."));
    assert!(content.contains("avcode cannot answer this request yet."));
}

#[test]
fn reasoning_keeps_summary_order_when_an_earlier_section_grows_at_completion() {
    let mut translator = Translator::new("codex-thread".into(), "turn-1".into());
    let mut trace = Vec::new();
    for (index, delta) in [(0, "First"), (2, "Third")] {
        trace.push(send(
            &mut translator,
            "item/reasoning/summaryTextDelta",
            json!({"itemId":"thought","summaryIndex":index,"delta":delta}),
        ));
    }
    trace.push(send(
        &mut translator,
        "item/completed",
        json!({"item":{"id":"thought","type":"reasoning",
            "summary":["First section", "Second section", "Third section"],"content":[]}}),
    ));
    let thought: String = events(&trace)
        .filter_map(|event| match event {
            ThreadEvent::ThoughtChunk { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(thought, "First section\n\nSecond section\n\nThird section");
}

#[test]
fn legacy_spawn_completion_can_identify_the_child_through_its_state() {
    let mut translator = Translator::new("codex-thread".into(), "turn-1".into());
    let early = translator.route(
        "item/agentMessage/delta",
        &json!({"threadId":"legacy-child","turnId":"child-turn","itemId":"answer","delta":"Child answer."}),
    );
    assert!(early.events.is_empty());
    let spawn = send(
        &mut translator,
        "item/completed",
        json!({"item":{"type":"collabAgentToolCall","id":"spawn","tool":"spawnAgent",
            "status":"completed","senderThreadId":"codex-thread","receiverThreadIds":[],
            "agentsStates":{"legacy-child":{"status":"running","message":null}}}}),
    );
    assert!(spawn.events.iter().any(|event| matches!(event,
        ThreadEvent::NativeSubagentEntry { id, item: avcode_events::NativeSubagentItem::MessageChunk { text }, .. }
        if id == "legacy-child" && text == "Child answer.")));
    assert_eq!(answer(&[spawn]), "");
}

fn send(translator: &mut Translator, method: &str, mut params: Value) -> Translation {
    params["threadId"] = json!("codex-thread");
    params["turnId"] = json!("turn-1");
    translator.translate(Message::Notification {
        method: method.into(),
        params,
    })
}

#[test]
fn reports_safe_structured_provider_failures() {
    for (info, failure, hint) in [
        (
            json!({"httpConnectionFailed":{"httpStatusCode":503}}),
            Failure::ProviderUnavailable,
            "provider",
        ),
        (
            json!({"responseStreamDisconnected":{"httpStatusCode":null}}),
            Failure::StreamDisconnected,
            "disconnected",
        ),
        (
            json!({"httpConnectionFailed":{"httpStatusCode":404}}),
            Failure::ModelUnavailable,
            "configured model",
        ),
        (
            json!("modelNotFound"),
            Failure::ModelUnavailable,
            "configured model",
        ),
    ] {
        let mut translator = Translator::new("codex-thread".into(), "turn-1".into());
        let out = send(
            &mut translator,
            "turn/completed",
            json!({"turn":{"id":"turn-1","status":"failed",
            "error":{"codexErrorInfo":info,"message":"PRIVATE /home/person/file"}}}),
        );
        assert_eq!(stop(&[out]), (StopReason::Failed, failure));
        assert!(failure.message().contains(hint));
    }
}

#[test]
fn shows_links_artifacts_and_nonbinary_tool_results() {
    let mut translator = Translator::new("codex-thread".into(), "turn-1".into());
    let items = [
        json!({"type":"webSearch","id":"links","results":[
            {"title":"Documentation","url":"https://example.org/first"},
            {"url":"https://example.org/second"}]}),
        json!({"type":"webSearch","id":"no-links","results":[]}),
        json!({"type":"imageView","id":"view","path":"/project/input.png"}),
        json!({"type":"imageGeneration","id":"image","savedPath":"/project/generated.png","result":"BINARY"}),
        json!({"type":"dynamicToolCall","id":"result","tool":"list","contentItems":[
            {"type":"inputText","text":"Found an artifact."},
            {"type":"resource","resource":{"blob":"BINARY"}}]}),
    ];
    let trace: Vec<_> = items
        .into_iter()
        .map(|item| send(&mut translator, "item/completed", json!({"item":item})))
        .collect();
    let calls: Vec<_> = events(&trace)
        .filter_map(|event| match event {
            ThreadEvent::ToolCall(call) => Some(call),
            _ => None,
        })
        .collect();
    assert_eq!(calls.len(), 5);
    assert_eq!(
        calls[0].content,
        [
            ToolCallContent::Text {
                text: "Documentation\n\n<https://example.org/first>".into()
            },
            ToolCallContent::Text {
                text: "<https://example.org/second>".into()
            },
        ]
    );
    assert!(calls[1].content.is_empty());
    assert_eq!(calls[2].kind, ToolKind::Read);
    assert_eq!(calls[2].locations[0].path, "/project/input.png");
    assert_eq!(calls[3].locations[0].path, "/project/generated.png");
    assert_eq!(
        calls[4].content,
        [
            ToolCallContent::Text {
                text: "Found an artifact.".into()
            },
            ToolCallContent::Text {
                text: "The tool returned a resource.".into()
            },
        ]
    );
    assert!(calls[3].raw_output.is_none());
    assert!(calls[4].raw_output.is_none());
}

#[test]
fn draft_text_and_checklist_have_independent_lifecycles() {
    let mut translator = Translator::new("codex-thread".into(), "turn-1".into());
    let trace = [
        send(
            &mut translator,
            "item/plan/delta",
            json!({"itemId":"draft","delta":"First " }),
        ),
        send(
            &mut translator,
            "turn/plan/updated",
            json!({"plan":[{"step":"Check","status":"inProgress"}]}),
        ),
        send(
            &mut translator,
            "item/plan/delta",
            json!({"itemId":"draft","delta":"draft" }),
        ),
        send(
            &mut translator,
            "item/completed",
            json!({"item":{"id":"draft","type":"plan","text":"Final draft"} }),
        ),
    ];
    assert_eq!(
        events(&trace)
            .filter(|event| matches!(event, ThreadEvent::Plan { .. }))
            .count(),
        1
    );
    let updates: Vec<_> = events(&trace)
        .filter_map(|event| match event {
            ThreadEvent::ToolCallUpdate(update) => Some(update),
            _ => None,
        })
        .collect();
    for (update, (expected, status)) in updates.iter().zip([
        ("First ", ToolStatus::InProgress),
        ("First draft", ToolStatus::InProgress),
        ("Final draft", ToolStatus::Completed),
    ]) {
        assert_eq!(update.status, Some(status));
        assert_eq!(
            update.content,
            Some(vec![ToolCallContent::Text {
                text: expected.into()
            }])
        );
    }
    assert_eq!(updates.len(), 3);
}

#[test]
fn stores_only_rate_limit_window_data_without_failing_the_turn() {
    let mut translator = Translator::new("codex-thread".into(), "turn-1".into());
    let params = json!({"rateLimits":{"primary":{"usedPercent":98.25,"windowDurationMins":300,
        "resetsAt":1791001700},"credits":{"balance":"PRIVATE"}}});
    let limits = translator.route("account/rateLimits/updated", &params);
    let [ThreadEvent::ToolCall(call)] = limits.events.as_slice() else {
        panic!("expected a usage-limit notice");
    };
    let stored: Value = serde_json::from_str(call.raw_output.as_deref().unwrap()).unwrap();
    assert_eq!(
        stored,
        json!({"primary":{"usedPercent":98.25,"windowDurationMins":300,"resetsAt":1791001700}})
    );
    assert!(
        translator
            .route("account/rateLimits/updated", &params)
            .events
            .is_empty()
    );
    assert_eq!(
        stop(&[send(
            &mut translator,
            "turn/completed",
            json!({"turn":{"status":"completed"}})
        )])
        .0,
        StopReason::Completed
    );
}

#[test]
fn denial_stays_on_the_target_tool_when_final_status_is_generic() {
    let mut translator = Translator::new("codex-thread".into(), "turn-1".into());
    for (id, kind, reason) in [
        ("command", "commandExecution", "Outside the working folder"),
        ("change", "fileChange", "Protected file"),
    ] {
        let item = |status: &str| json!({"item":{"id":id,"type":kind,"status":status}});
        let started = send(&mut translator, "item/started", item("inProgress"));
        let [ThreadEvent::ToolCall(call)] = started.events.as_slice() else {
            panic!("expected the original tool call");
        };
        let reviewed = send(
            &mut translator,
            "item/autoApprovalReview/completed",
            json!({
                "targetItemId":id,"review":{"status":"denied","rationale":reason}
            }),
        );
        let complete = send(&mut translator, "item/completed", item("completed"));
        for out in [reviewed, complete] {
            let [ThreadEvent::ToolCallUpdate(update)] = out.events.as_slice() else {
                panic!("expected to update the existing tool call");
            };
            assert_eq!(update.id, call.id);
            assert_eq!(update.status, Some(ToolStatus::Failed));
            assert!(
                matches!(update.content.as_deref(), Some([ToolCallContent::Text { text }]) if text.ends_with(reason))
            );
        }
    }
}

#[test]
fn unowned_and_unknown_traffic_leaves_the_turn_open() {
    let mut translator = Translator::new("codex-thread".into(), "turn-1".into());
    for (method, params) in [
        ("unknown/startup", json!({"ignored":"future"})),
        (
            "item/agentMessage/delta",
            json!({"itemId":"legacy","delta":"Unscoped"}),
        ),
        (
            "item/agentMessage/delta",
            json!({"threadId":"foreign","turnId":"turn-1","itemId":"foreign","delta":"Foreign"}),
        ),
        (
            "turn/completed",
            json!({"threadId":"codex-thread","turnId":"old","turn":{"status":"completed"}}),
        ),
    ] {
        let out = translator.route(method, &params);
        assert!(out.events.is_empty());
        assert!(out.action.is_none());
    }
    let output = send(
        &mut translator,
        "item/agentMessage/delta",
        json!({"itemId":"owned","delta":"Owned"}),
    );
    assert_eq!(answer(&[output]), "Owned");
    assert_eq!(
        stop(&[send(
            &mut translator,
            "turn/completed",
            json!({"turn":{"status":"completed"}})
        )])
        .0,
        StopReason::Completed
    );
}

#[test]
fn command_actions_and_mcp_names_stay_distinct() {
    let mut translator = Translator::new("codex-thread".into(), "turn-1".into());
    let items = [
        json!({"type":"commandExecution","id":"command","command":"search notes","commandActions":[
            {"type":"read","path":"/project/notes"},{"type":"search","query":"status"},
            {"type":"listFiles","path":"/project"}
        ]}),
        json!({"type":"mcpToolCall","id":"first","server":"catalog","tool":"lookup"}),
        json!({"type":"mcpToolCall","id":"second","server":"archive","tool":"lookup"}),
    ];
    let trace: Vec<_> = items
        .into_iter()
        .map(|item| send(&mut translator, "item/completed", json!({"item":item})))
        .collect();
    let calls: Vec<_> = events(&trace)
        .filter_map(|event| match event {
            ThreadEvent::ToolCall(call) => Some(call),
            _ => None,
        })
        .collect();
    assert_eq!(
        calls[0].content,
        [
            "Reads /project/notes",
            "Searches for status",
            "Lists files in /project"
        ]
        .map(|text| ToolCallContent::Text { text: text.into() })
    );
    assert_eq!(calls[1].title, "catalog: lookup");
    assert_eq!(calls[2].title, "archive: lookup");
    assert_ne!(calls[1].id, calls[2].id);
}
