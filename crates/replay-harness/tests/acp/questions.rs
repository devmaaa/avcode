//! The ACP v1 elicitation callback remains separate from permissions.

use super::*;
use avcode_events::{
    QuestionAnswer, QuestionDeclineReason, QuestionId, QuestionOutcome, QuestionRequest,
    QuestionResponse,
};

fn exact(id: Value, result: Value) -> Value {
    let mut response = json!({"jsonrpc":"2.0"});
    response["id"] = id;
    response["result"] = result;
    json!({"expect_line": format!("{response}\n")})
}

async fn next_question(replay: &mut Replay) -> (QuestionId, QuestionRequest) {
    loop {
        match replay.event().await {
            ThreadEvent::QuestionRequested { id, question } => return (id, question),
            ThreadEvent::TurnEnd { detail, .. } => panic!("expected a question, got {detail:?}"),
            _ => {}
        }
    }
}

#[tokio::test]
async fn person_answers_and_declines_acp_forms_with_their_original_rpc_id() {
    for declined in [false, true] {
        let result = if declined {
            json!({"action":"decline"})
        } else {
            json!({"action":"accept","content":{"publish":false}})
        };
        let mut replay = Replay::start(|dir| {
            turn(
                dir,
                &[
                    recording("elicitation-form"),
                    exact(json!("form"), result),
                    completed(4),
                ],
            )
        })
        .await;
        replay.prompt(PROMPT);
        let (id, question) = next_question(&mut replay).await;
        assert_eq!(question.tool_call.unwrap().0, "metadata");
        assert!(
            question
                .questions
                .iter()
                .any(|q| q.key == "publish" && q.required)
        );
        let answers = vec![QuestionResponse {
            key: "publish".into(),
            selected: vec!["False".into()],
            text: None,
        }];
        let (answer, outcome) = if declined {
            (QuestionAnswer::Declined, QuestionOutcome::Declined)
        } else {
            (
                QuestionAnswer::Answered {
                    answers: answers.clone(),
                },
                QuestionOutcome::Answered { answers },
            )
        };
        replay
            .engine
            .send(Command::AnswerQuestion {
                thread: replay.thread.clone(),
                id: id.clone(),
                answer,
                request: Some(RequestId(19)),
            })
            .unwrap();
        assert_eq!(
            replay.event().await,
            ThreadEvent::QuestionResolved { id, outcome }
        );
        assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    }
}

#[tokio::test]
async fn turns_continue_after_unsafe_acp_elicitations_are_declined() {
    let mut replay = Replay::start(|dir| {
        turn(
            dir,
            &[
                recording("elicitation-unsafe"),
                exact(json!(11), json!({"action":"decline"})),
                exact(json!("secret"), json!({"action":"decline"})),
                exact(json!("unknown"), json!({"action":"decline"})),
                exact(json!("unlinked"), json!({"action":"decline"})),
                completed(4),
            ],
        )
    })
    .await;
    replay.prompt(PROMPT);
    let log = replay.until_end().await;
    assert_eq!(end(&log, StopReason::Completed), None);
    assert!(
        !log.iter()
            .any(|event| matches!(event, ThreadEvent::QuestionRequested { .. }))
    );
    let saved = serde_json::to_string(&log).unwrap();
    for marker in [
        "path-sentinel",
        "access-sentinel",
        "private-answer-sentinel",
        "Unknown question sentinel",
        "Unlinked question sentinel",
    ] {
        assert!(!saved.contains(marker));
    }
    assert!(log.iter().any(|event| matches!(
        event, ThreadEvent::ToolCall(call)
        if call.id.0 == "harness-tool"
            && call.title == "Question declined"
            && call.kind == avcode_events::ToolKind::Other
            && call.status == avcode_events::ToolStatus::Failed
            && call.content == [avcode_events::ToolCallContent::Text {
                text: "Antigravity asked for a secret. avcode does not handle secrets. Use the Antigravity CLI to answer.".into(),
            }]
    )));
    use QuestionDeclineReason::*;
    let declines: Vec<_> = log
        .into_iter()
        .filter(|event| matches!(event, ThreadEvent::QuestionDeclined { .. }))
        .collect();
    assert_eq!(
        declines,
        [
            (Link, Some("sample.test")),
            (Secret, None),
            (Form, None),
            (OutsideTurn, None),
        ]
        .map(|(reason, host)| ThreadEvent::QuestionDeclined {
            reason,
            harness: "Antigravity".into(),
            host: host.map(str::to_owned),
            subagent: None,
        })
    );
}

#[tokio::test]
async fn a_cancelled_acp_callback_gets_one_cancel_reply() {
    let mut replay = Replay::start(|dir| {
        turn(
            dir,
            &[
                recording("elicitation-form"),
                json!({"wait_file":"withdraw"}),
                recording("elicitation-withdrawn"),
                exact(json!("form"), json!({"action":"cancel"})),
                completed(4),
            ],
        )
    })
    .await;
    replay.prompt(PROMPT);
    let (id, _) = next_question(&mut replay).await;
    std::fs::write(replay.directory.path().join("withdraw"), []).unwrap();
    assert_eq!(
        replay.event().await,
        ThreadEvent::QuestionResolved {
            id,
            outcome: QuestionOutcome::Withdrawn
        }
    );
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn a_native_choice_uses_the_question_path_even_when_tool_policy_auto_allows() {
    for (mode, decline) in [
        (PermissionMode::Ask, false),
        (PermissionMode::FullAccess, false),
        (PermissionMode::Ask, true),
    ] {
        let outcome = if decline {
            json!({"outcome":"cancelled"})
        } else {
            json!({"outcome":"selected","optionId":"2"})
        };
        let mut replay = Replay::start_in(
            |dir| {
                let mut steps = turn(
                    dir,
                    &[
                        recording("native-question"),
                        exact(json!("native-question"), json!({"outcome":outcome})),
                        completed(4),
                    ],
                );
                if mode == PermissionMode::FullAccess {
                    let [set, ack] = legacy_mode(3, "auto");
                    steps[4] = set;
                    steps[5] = ack;
                }
                steps
            },
            mode,
        )
        .await;
        replay.prompt(PROMPT);
        let (id, question) = loop {
            match replay.event().await {
                ThreadEvent::QuestionRequested { id, question } => break (id, question),
                ThreadEvent::PermissionRequest { .. } => {
                    panic!("a question is never a tool approval")
                }
                ThreadEvent::TurnEnd { detail, .. } => {
                    panic!("expected a question, got {detail:?}")
                }
                _ => {}
            }
        };
        assert_eq!(question.questions[0].options[1].label, "Needs review");
        let answer = if decline {
            QuestionAnswer::Declined
        } else {
            QuestionAnswer::Answered {
                answers: vec![QuestionResponse {
                    key: question.questions[0].key.clone(),
                    selected: vec![question.questions[0].options[1].label.clone()],
                    text: None,
                }],
            }
        };
        replay
            .engine
            .send(Command::AnswerQuestion {
                thread: replay.thread.clone(),
                id,
                answer,
                request: None,
            })
            .unwrap();
        assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    }
}

#[tokio::test]
async fn a_pending_callback_id_cannot_open_a_second_card_but_can_be_reused() {
    // Schema-built new request with the same ID as the recorded permission.
    let form = stdout(
        &json!({"jsonrpc":"2.0","id":"permission-1","method":"elicitation/create","params":{
            "sessionId":SESSION,"mode":"form","message":"Publish?",
            "requestedSchema":{"type":"object","properties":{"publish":{"type":"boolean"}},"required":["publish"]}
        }}),
    );
    let mut replay = Replay::start(|dir| {
        turn(
            dir,
            &[
                recording("permission-allow"),
                form.clone(),
                message("Two callbacks delivered."),
                exact(
                    json!("permission-1"),
                    json!({"outcome":{"outcome":"selected","optionId":"yes"}}),
                ),
                form,
                exact(json!("permission-1"), json!({"action":"decline"})),
                completed(4),
            ],
        )
    })
    .await;
    replay.prompt(PROMPT);
    let mut permission = None;
    loop {
        match replay.event().await {
            ThreadEvent::PermissionRequest { id, options, .. } => {
                permission = Some((id, options[0].id.clone()));
            }
            ThreadEvent::MessageChunk { .. } => break,
            ThreadEvent::QuestionRequested { .. } => {
                panic!("the duplicate ID opened a second card")
            }
            ThreadEvent::TurnEnd { .. } => panic!("the permission did not wait"),
            _ => {}
        }
    }
    let (id, option) = permission.unwrap();
    replay
        .engine
        .answer_fixture_permission(Command::AnswerPermission {
            reviewed_through: None,
            request: None,
            thread: replay.thread.clone(),
            id,
            outcome: avcode_events::PermissionOutcome::Selected { option },
        })
        .unwrap();
    let (id, _) = next_question(&mut replay).await;
    replay
        .engine
        .send(Command::AnswerQuestion {
            thread: replay.thread.clone(),
            id,
            answer: QuestionAnswer::Declined,
            request: None,
        })
        .unwrap();
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}
