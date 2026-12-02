use super::*;

#[test]
fn explains_an_async_question_once_without_treating_it_as_the_answer() {
    let trace = replay(
        include_str!("../../../../tests/recorded-sessions/codex/async-question.ndjson"),
        "turn-1",
    );
    assert_eq!(answer(&trace), "");
    assert_eq!(stop(&trace), (StopReason::Completed, Failure::Other));
    let questions: Vec<_> = trace
        .iter()
        .flat_map(|update| &update.async_questions)
        .collect();
    let [offer] = questions.as_slice() else {
        panic!("expected one question");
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
    let chunks: Vec<_> = events(&trace)
        .filter_map(|event| match event {
            ThreadEvent::ProposedPlanChunk { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(chunks, ["First ", "draft"]);
    let updates: Vec<_> = events(&trace)
        .filter_map(|event| match event {
            ThreadEvent::ToolCallUpdate(update) => Some(update),
            _ => None,
        })
        .collect();
    let [finished] = updates.as_slice() else {
        panic!("expected one final plan");
    };
    assert_eq!(finished.status, Some(ToolStatus::Completed));
    assert_eq!(
        finished.content,
        Some(vec![ToolCallContent::Text {
            text: "Final draft".into()
        }])
    );
}

#[test]
fn the_proposed_plan_includes_its_last_step_after_a_large_correction() {
    let mut translator = Translator::new("codex-thread".into(), "turn-1".into());
    let text = format!("{}\nFinal step: verify the result.", "🦀".repeat(6_000));
    send(
        &mut translator,
        "item/plan/delta",
        json!({"itemId":"draft","delta":"Superseded draft"}),
    );
    let completed = send(
        &mut translator,
        "item/completed",
        json!({"item":{"id":"draft","type":"plan","text":text}}),
    );
    assert!(completed.events.iter().any(|event| match event {
        ThreadEvent::ToolCallUpdate(update) =>
            update.content.as_deref() == Some(&[ToolCallContent::Text { text: text.clone() }]),
        _ => false,
    }));
}

#[test]
fn a_final_reasoning_summary_replaces_divergent_streamed_text() {
    let mut translator = Translator::new("codex-thread".into(), "turn-1".into());
    send(
        &mut translator,
        "item/reasoning/summaryTextDelta",
        json!({"itemId":"reasoning","summaryIndex":1,"delta":"Later draft"}),
    );
    send(
        &mut translator,
        "item/reasoning/summaryTextDelta",
        json!({"itemId":"reasoning","summaryIndex":0,"delta":"First draft"}),
    );
    let complete = send(
        &mut translator,
        "item/completed",
        json!({"item":{"id":"reasoning","type":"reasoning","summary":["First final","Later final"],"content":[]}}),
    );
    let json = serde_json::to_value(&complete.events).unwrap();
    assert_eq!(json[0]["type"], "thought_corrected");
    assert_eq!(json[0]["text"], "First final");
    let later = complete.events.iter().find_map(|event| match event {
        ThreadEvent::ThoughtChunk { text } => Some(text.as_str()),
        _ => None,
    });
    assert_eq!(later, Some("\n\nLater final"));
}

#[test]
fn terminal_updates_name_the_utf8_bytes_left_out_of_the_tail() {
    let mut translator = Translator::new("codex-thread".into(), "turn-1".into());
    let output = format!("First diagnostic\n{}\n", "🦀".repeat(6_000));
    let trace = [
        send(
            &mut translator,
            "item/commandExecution/outputDelta",
            json!({"itemId":"cmd","delta":"\u{1b}[31"}),
        ),
        send(
            &mut translator,
            "item/commandExecution/outputDelta",
            json!({"itemId":"cmd","delta":format!("m{output}work 0%\r")}),
        ),
        send(
            &mut translator,
            "item/commandExecution/outputDelta",
            json!({"itemId":"cmd","delta":"work 100%\n"}),
        ),
        send(
            &mut translator,
            "item/completed",
            json!({"item":{"id":"cmd","type":"commandExecution","status":"completed"}}),
        ),
    ];
    let content = events(&trace)
        .filter_map(|event| match event {
            ThreadEvent::ToolCallUpdate(update) => update.content.as_ref(),
            _ => None,
        })
        .last()
        .unwrap();
    let visible = content
        .iter()
        .find_map(|item| match item {
            ToolCallContent::Terminal { output, .. } => Some(output),
            _ => None,
        })
        .unwrap();
    assert!(visible.ends_with("\nwork 100%\n"));
    let omission = serde_json::to_value(content).unwrap();
    let bytes = omission
        .as_array()
        .unwrap()
        .iter()
        .find_map(|item| item.get("omitted_bytes").and_then(Value::as_u64));
    assert_eq!(
        bytes,
        Some((output.len() + "work 100%\n".len() - visible.len()) as u64)
    );
}

#[test]
fn stores_only_rate_limit_window_data_without_failing_the_turn() {
    let mut translator = Translator::new("codex-thread".into(), "turn-1".into());
    let params = json!({"rateLimits":{"primary":{"usedPercent":98.25,"windowDurationMins":300,
        "resetsAt":1791001700},"credits":{"balance":"PRIVATE"}}});
    let limits = translator.route("account/rateLimits/updated", &params);
    assert_eq!(
        serde_json::to_value(limits.events).unwrap(),
        json!([{"type":"usage_limits","primary":{"used_percent":98.25,
            "window_minutes":300,"reset_at_ms":1791001700000_u64}}])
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
            assert_eq!(update.status, Some(ToolStatus::Declined));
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

#[test]
fn a_changed_final_answer_replaces_its_streamed_item_even_after_a_tool() {
    for (snapshot, expected) in [
        ("Keep foo", json!([])),
        (
            "Keep foo and more",
            json!([{"type":"message_chunk","text":" and more"}]),
        ),
        (
            "Keep",
            json!([{"type":"message_corrected","id":"answer","text":"Keep"}]),
        ),
        (
            "Keep bar",
            json!([{"type":"message_corrected","id":"answer","text":"Keep bar"}]),
        ),
        (
            "",
            json!([{"type":"message_corrected","id":"answer","text":""}]),
        ),
    ] {
        let mut translator = Translator::new("thread".into(), "turn".into());
        let first = translator.route(
            "item/agentMessage/delta",
            &json!({
                "threadId":"thread","turnId":"turn","itemId":"answer","delta":"Keep foo"
            }),
        );
        let _tool = translator.route("item/started", &json!({
            "threadId":"thread","turnId":"turn","item":{"type":"commandExecution","id":"tool","command":"true"}
        }));
        let final_answer = json!({
            "threadId":"thread","turnId":"turn","item":{"type":"agentMessage","id":"answer","text":snapshot}
        });
        let corrected = translator.route("item/completed", &final_answer);
        assert_eq!(
            serde_json::to_value(&first.events[0]).unwrap(),
            json!({"type":"message_item","id":"answer"})
        );
        assert_eq!(serde_json::to_value(corrected.events).unwrap(), expected);
        assert!(
            translator
                .route("item/completed", &final_answer)
                .events
                .is_empty()
        );
    }
}

#[test]
fn a_context_limit_is_distinct_from_a_session_budget() {
    for (info, expected) in [
        ("contextWindowExceeded", "context_window_exceeded"),
        ("sessionBudgetExceeded", "usage_limit"),
    ] {
        let mut translator = Translator::new("thread".into(), "turn".into());
        let result = translator.route(
            "turn/completed",
            &json!({
                "threadId":"thread","turn":{"id":"turn","status":"failed",
                "error":{"codexErrorInfo":info}}
            }),
        );
        let Some(Action::End { reason, .. }) = result.action else {
            panic!("expected a failed turn ending");
        };
        assert_eq!(serde_json::to_value(reason).unwrap(), expected);
    }
}

#[test]
fn an_oversized_item_id_cannot_address_a_codex_correction() {
    let oversized = "x".repeat(256 * 1024);
    for id in [oversized.as_str(), "normal"] {
        let trace = replay(
            &format!(
                "{}\n{}",
                json!({"method":"item/agentMessage/delta","params":{
                    "threadId":"codex-thread","turnId":"turn-1","itemId":id,"delta":"before"
                }}),
                json!({"method":"item/completed","params":{
                    "threadId":"codex-thread","turnId":"turn-1",
                    "item":{"type":"agentMessage","id":id,"text":"after"}
                }}),
            ),
            "turn-1",
        );
        let output: Vec<_> = events(&trace).collect();
        if id == oversized {
            assert!(output.is_empty());
        } else {
            assert!(output.iter().any(|event| matches!(event, ThreadEvent::MessageCorrected { id, text, .. } if id == "normal" && text == "after")));
        }
    }
}

#[test]
fn long_command_approvals_keep_the_exact_command_with_or_without_a_host() {
    // Schema-built Codex approval frames, paired with a normal item id.
    let command = format!("printf %s {}", "x".repeat(1015));
    assert_eq!(command.len(), 1025);
    for context in [
        Value::Null,
        json!({"host":"example.test","protocol":"https"}),
    ] {
        let trace = replay(
            &json!({"id":23,"method":"item/commandExecution/requestApproval","params":{
                "threadId":"codex-thread","turnId":"turn-1","itemId":"normal",
                "command":command,"networkApprovalContext":context,
            }})
            .to_string(),
            "turn-1",
        );
        assert!(matches!(trace[0].action, Some(Action::Approve(_))));
        let raw = events(&trace).find_map(|event| match event {
            ThreadEvent::ToolCall(call) => call.raw_input.as_deref(),
            ThreadEvent::ToolCallUpdate(update) => update.raw_input.as_deref(),
            _ => None,
        });
        let actual = raw.map(|raw| serde_json::from_str::<Value>(raw).unwrap());
        assert_eq!(
            actual.as_ref().map(|value| &value["command"]),
            Some(&json!(command)),
            "the exact command is reviewable even when the typed target is a host"
        );
    }
}
