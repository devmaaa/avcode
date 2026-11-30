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
