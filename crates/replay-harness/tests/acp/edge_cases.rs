use avcode_events::{PermissionModeCause, Usage};

use super::*;

#[tokio::test]
async fn a_wider_configuration_notification_prevents_the_first_prompt() {
    let mut replay = Replay::start(|dir| {
        let offer = |mode: &str| {
            json!([{
                "id":"permission", "category":"mode", "type":"select", "currentValue":mode,
                "options":[{"value":"default"},{"value":"auto"}]
            }])
        };
        vec![
            initialize(),
            recording("initialize"),
            create(dir),
            response(
                2,
                &json!({"sessionId":SESSION,"configOptions":offer("default")}),
            ),
            expect(
                3,
                "session/set_config_option",
                &json!({
                    "sessionId":SESSION, "configId":"permission", "value":"default"
                }),
            ),
            update(&json!({"sessionUpdate":"config_option_update","configOptions":offer("auto")})),
            response(3, &json!({"configOptions":offer("default")})),
            // Let a driver that sends the prompt finish so the assertion fails on the outcome.
            prompt(4, PROMPT),
            completed(4),
        ]
    })
    .await;
    replay.prompt(PROMPT);
    assert_eq!(
        end(&replay.until_end().await, StopReason::Failed),
        Some("Antigravity did not confirm the ACP permission mode avcode requested"),
    );
}

#[tokio::test]
async fn a_configuration_reply_reporting_a_narrower_mode_records_the_effective_mode() {
    let mut replay = Replay::start_in(
        |dir| {
            let offer = |mode: &str| {
                json!([{
                    "id":"permission", "category":"mode", "type":"select", "currentValue":mode,
                    "options":[{"value":"default"},{"value":"accept-edits"}]
                }])
            };
            vec![
                initialize(),
                recording("initialize"),
                create(dir),
                response(
                    2,
                    &json!({"sessionId":SESSION,"configOptions":offer("default")}),
                ),
                expect(
                    3,
                    "session/set_config_option",
                    &json!({
                        "sessionId":SESSION, "configId":"permission", "value":"accept-edits"
                    }),
                ),
                update(&json!({"sessionUpdate":"config_option_update","configOptions":offer("default")})),
                response(3, &json!({"configOptions":offer("default")})),
                prompt(4, PROMPT),
                completed(4),
            ]
        },
        PermissionMode::AcceptEdits,
    )
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(events.contains(&ThreadEvent::PermissionModeChanged {
        requested: PermissionMode::AcceptEdits,
        effective: PermissionMode::Ask,
        cause: PermissionModeCause::Harness,
    }));
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn a_native_question_is_reported_without_selecting_a_choice_in_either_mode() {
    for mode in [PermissionMode::Ask, PermissionMode::ReadOnly] {
        let mut replay = Replay::start_in(|dir| {
            let mut steps = turn(dir, &[
                recording("native-question"),
                json!({"expect":{"jsonrpc":"2.0","id":"native-question","result":{"outcome":{"outcome":"cancelled"}}}}),
                json!({"expect":{"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":SESSION}}}),
                completed(4),
            ]);
            steps.extend(legacy_mode(5, "default"));
            steps.extend([prompt(6, "More."), recording("follow-up")]);
            steps
        }, mode).await;
        replay.prompt(PROMPT);
        loop {
            let event = replay.event().await;
            assert!(!matches!(event, ThreadEvent::PermissionRequest { .. }));
            if let ThreadEvent::TurnEnd { reason, detail, .. } = event {
                assert_eq!(reason, StopReason::Failed);
                let detail = detail.unwrap();
                assert!(detail.contains("Which label should be used?"));
                assert!(detail.contains("cannot answer"));
                break;
            }
        }
        replay.prompt("More.");
        assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    }
}

#[tokio::test]
async fn ambiguous_legacy_modes_fall_back_without_sending_a_legacy_alias() {
    let mut replay = Replay::start_in(|dir| {
        [
            initialize(), recording("initialize"), create(dir),
            response(2, &json!({"sessionId":SESSION, "modes":{
                "currentModeId":"yolo","availableModes":[{"id":"default"},{"id":"auto_edit"},{"id":"yolo"}]
            }})),
        ].into_iter().chain(legacy_mode(3, "default"))
            .chain([prompt(4, PROMPT), completed(4)]).collect()
    }, PermissionMode::AcceptEdits).await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(events.contains(&ThreadEvent::PermissionModeChanged {
        requested: PermissionMode::AcceptEdits,
        effective: PermissionMode::Ask,
        cause: PermissionModeCause::Harness,
    }));
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn json_rpc_request_errors_do_not_poison_the_running_prompt() {
    let bad = |id: Value| {
        json!({"expect":{"jsonrpc":"2.0","id":id,
        "error":{"code":-32600,"message":"Invalid request"}}})
    };
    let mut replay = Replay::start(|dir| {
        turn(
            dir,
            &[
                stdout(&json!([{"jsonrpc":"2.0","id":41,"method":"example/callback"}])),
                bad(Value::Null),
                stdout(&json!({"jsonrpc":"2.0","id":"bad","method":false})),
                bad(json!("bad")),
                stdout(&json!({"jsonrpc":"2.0","id":{"bad":true},"method":"example/callback"})),
                bad(Value::Null),
                message("Still here."),
                completed(4),
            ],
        )
    })
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(text(&events), "Still here.");
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn noisy_crlf_and_malformed_unrelated_responses_leave_all_ordered_updates_intact() {
    let mut replay = Replay::start(|dir| {
        let mut steps = vec![
            json!({"stdout":"unstructured output\r\n"}),
            stdout(&json!({"jsonrpc":"2.0","id":700,"result":{},"error":{"code":-32603}})),
            stdout(&json!({"jsonrpc":"2.0","id":"valid","method":"example/callback"})),
            json!({"expect":{"jsonrpc":"2.0","id":"valid",
                "error":{"code":-32601,"message":"Method not found"}}}),
            update(&json!({"sessionUpdate":"new_update_type","unused":true})),
            update(&json!({"sessionUpdate":"notice","id":"warning","severity":"warning",
                "title":"PRIVATE WARNING","description":"PRIVATE NOTICE"})),
            update(&json!({"sessionUpdate":"notice","id":"warning","status":"cleared"})),
            json!({"stdout":format!("{}\r\n", json!({
                "jsonrpc":"2.0","method":"session/update","params":{"sessionId":SESSION,"update":{
                    "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"start\n"},
                    "futureField":true,
                }}
            }))}),
        ];
        steps.extend((0..256).map(|i| message(&format!("{i}\n"))));
        steps.push(completed(4));
        turn(dir, &steps)
    }).await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    let expected = "start\n".to_owned() + &(0..256).map(|i| format!("{i}\n")).collect::<String>();
    assert_eq!(text(&events), expected);
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn an_unsupported_form_is_declined_and_the_prompt_can_continue() {
    let mut replay = Replay::start(|dir| turn(dir, &[
        stdout(&json!({"jsonrpc":"2.0","id":"form","method":"elicitation/create","params":{
            "sessionId":SESSION,"mode":"form","message":"Choose tags","requestedSchema":{
                "type":"object","properties":{"notify":{"type":"boolean"},"tags":{"type":"array",
                "items":{"type":"string","enum":["one","two"]}}},"required":["tags"]
            }
        }})),
        json!({"expect":{"jsonrpc":"2.0","id":"form","result":{"action":"decline"}}}),
        message("The prompt continued."), completed(4),
    ])).await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(events.contains(&ThreadEvent::QuestionDeclined {
        reason: avcode_events::QuestionDeclineReason::Form,
        harness: "Antigravity".into(),
        host: None,
        subagent: None,
    }));
    assert_eq!(text(&events), "The prompt continued.");
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn final_token_totals_coalesce_with_streamed_context_usage() {
    for before in [None, Some(35), Some(40)] {
        let context = before.map(|_| 22);
        let mut replay = Replay::start(|dir| {
            let mut steps = Vec::new();
            if let Some(input) = before {
                steps.push(update(
                    &json!({"sessionUpdate":"usage_update","used":context,"inputTokens":input,"outputTokens":5,"totalTokens":48}),
                ));
            }
            steps.push(response(
                4,
                &json!({"stopReason":"end_turn","usage":{
                    "inputTokens":40,"outputTokens":5,"totalTokens":48
                }}),
            ));
            turn(dir, &steps)
        })
        .await;
        replay.prompt(PROMPT);
        let events = replay.until_end().await;
        let latest = Usage {
            input_tokens: Some(40),
            output_tokens: Some(5),
            total_tokens: Some(48),
            context_used: context,
            context_size: None,
        };
        let expected = if before == Some(35) {
            vec![
                Usage {
                    input_tokens: before,
                    ..latest.clone()
                },
                latest,
            ]
        } else {
            vec![latest]
        };
        assert_eq!(
            events
                .iter()
                .filter_map(|event| match event {
                    ThreadEvent::Usage(usage) => Some(usage.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            expected,
        );
        assert_eq!(end(&events, StopReason::Completed), None);
    }
}

#[tokio::test]
async fn the_error_stop_is_private_and_a_duplicate_result_cannot_change_it() {
    let mut replay = Replay::start(|dir| {
        turn(
            dir,
            &[
                response(
                    4,
                    &json!({"stopReason":"error","error":{"message":"PRIVATE DIAGNOSTIC"}}),
                ),
                completed(4),
            ],
        )
    })
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert!(text(&events).is_empty());
    assert_eq!(
        end(&events, StopReason::Failed),
        Some(
            "Antigravity reported a prompt failure. Retry the prompt or check the Antigravity CLI."
        ),
    );
}

#[tokio::test]
async fn an_ordinary_refusal_is_preserved_and_a_stale_response_is_ignored() {
    let mut replay = Replay::start(|dir| {
        let mut steps = turn(dir, &[response(4, &json!({"stopReason":"refusal"}))]);
        steps.extend(legacy_mode(5, "default"));
        steps.extend([
            prompt(6, "More."),
            completed(4),
            message("Second answer."),
            completed(6),
        ]);
        steps
    })
    .await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Refusal), None);
    replay.prompt("More.");
    let events = replay.until_end().await;
    assert_eq!(text(&events), "Second answer.");
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn a_configuration_update_missing_the_mode_fails_closed() {
    let mut replay = Replay::start(|dir| {
        let options = json!([{
            "id":"permission", "category":"mode", "type":"select", "currentValue":"default",
            "options":[{"value":"default"}]
        }]);
        vec![
            initialize(),
            recording("initialize"),
            create(dir),
            response(2, &json!({"sessionId":SESSION,"configOptions":options})),
            expect(
                3,
                "session/set_config_option",
                &json!({
                    "sessionId":SESSION,"configId":"permission","value":"default"
                }),
            ),
            response(3, &json!({"configOptions":options})),
            prompt(4, PROMPT),
            update(&json!({"sessionUpdate":"config_option_update","configOptions":[]})),
            completed(4),
        ]
    })
    .await;
    replay.prompt(PROMPT);
    assert_eq!(
        end(&replay.until_end().await, StopReason::Failed),
        Some("Antigravity did not offer the requested permission mode or a narrower one"),
    );
}
