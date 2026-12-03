//! Stdio control replies for Claude's questions.

use super::*;
use avcode_events::{QuestionAnswer, QuestionDeclineReason, QuestionOutcome, QuestionResponse};

fn exact(value: &Value) -> Value {
    json!({"expect_line": format!("{value}\n")})
}

pub(super) fn deny(id: &str) -> Value {
    exact(&json!({"type":"control_response","response":{
        "subtype":"success","request_id":id,
        "response":{"behavior":"deny","message":"Permission was rejected in avcode."}
    }}))
}

#[tokio::test]
async fn a_question_survives_a_narrowing_with_many_buffered_frames() {
    let mut replay = Replay::start(&[
        message(PROMPT), started("prompt"), emit("question.ndjson"),
        modes::set_mode("dontAsk"),
        json!({"repeat":{"text":"{\"type\":\"keep_alive\"}\n","count":200}}),
        frame(&json!({"type":"control_response","response":{
            "request_id":"avcode-set-mode-{{modeRequest}}","subtype":"success","response":{"mode":"dontAsk"}
        }})),
        deny("question"),
        modes::success(),
    ]).await;
    replay.prompt(PROMPT);
    assert!(matches!(
        replay.event().await,
        ThreadEvent::UserMessage { .. }
    ));
    let ThreadEvent::QuestionRequested { id, .. } = replay.event().await else {
        panic!("expected a question");
    };
    replay
        .engine
        .send(Command::SetPermissionMode {
            thread: replay.thread.clone(),
            mode: PermissionMode::ReadOnly,
            request: None,
        })
        .unwrap();
    assert!(matches!(
        replay.event().await,
        ThreadEvent::PermissionModeChanged {
            effective: PermissionMode::ReadOnly,
            ..
        }
    ));
    replay
        .engine
        .send(Command::AnswerQuestion {
            thread: replay.thread.clone(),
            id: id.clone(),
            answer: QuestionAnswer::Declined,
            request: None,
        })
        .unwrap();
    assert_eq!(
        replay.event().await,
        ThreadEvent::QuestionResolved {
            id,
            outcome: QuestionOutcome::Declined
        }
    );
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn answers_echo_the_control_id_and_preserve_the_original_input() {
    let input = json!({"metadata":{"source":"replay"},"questions":[
        {"question":"Which checks?","header":"Checks","multiSelect":true,"options":[{"label":"Tests"},{"label":"Lint"}]},
        {"question":"Which scope?","header":"Scope","multiSelect":false,"options":[{"label":"Workspace"}]}
    ]});
    let mut updated = input.clone();
    updated["answers"] =
        json!({"Which checks?":"Tests, Lint, \"Docs, too\"", "Which scope?":"Workspace"});
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        frame(&json!({"type":"control_request","request_id":"check-choices","request":{
            "subtype":"can_use_tool","tool_name":"AskUserQuestion","tool_use_id":"choose-checks","input":input
        }})),
        exact(&json!({"type":"control_response","response":{
            "subtype":"success","request_id":"check-choices","response":{
                "behavior":"allow","updatedInput":updated
            }
        }})),
        modes::success(),
    ])
    .await;
    replay.prompt(PROMPT);
    assert!(matches!(
        replay.event().await,
        ThreadEvent::UserMessage { .. }
    ));
    let ThreadEvent::QuestionRequested { id, question } = replay.event().await else {
        panic!("expected a question");
    };
    assert_eq!(question.tool_call.unwrap().0, "choose-checks");
    assert!(question.questions[0].multi_select);
    let answers = vec![
        QuestionResponse {
            key: question.questions[0].key.clone(),
            selected: vec!["Tests".into(), "Lint".into()],
            text: Some("Docs, too".into()),
        },
        QuestionResponse {
            key: question.questions[1].key.clone(),
            selected: vec!["Workspace".into()],
            text: None,
        },
    ];
    replay
        .engine
        .send(Command::AnswerQuestion {
            thread: replay.thread.clone(),
            id: id.clone(),
            answer: QuestionAnswer::Answered {
                answers: answers.clone(),
            },
            request: None,
        })
        .unwrap();
    assert_eq!(
        replay.event().await,
        ThreadEvent::QuestionResolved {
            id,
            outcome: QuestionOutcome::Answered { answers },
        }
    );
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn secret_and_unknown_shapes_are_denied_without_publishing_the_input() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        emit("question-unsafe.ndjson"),
        deny("secret-question"),
        deny("unknown-question"),
        modes::success(),
    ])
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
        "Synthetic private sentinel",
        "never-store-this",
        "Malformed sentinel",
        "Unannounced output sentinel",
    ] {
        assert!(!saved.contains(marker));
    }
    let declines: Vec<_> = log
        .into_iter()
        .filter(|event| matches!(event, ThreadEvent::QuestionDeclined { .. }))
        .collect();
    assert_eq!(
        declines,
        [QuestionDeclineReason::Secret, QuestionDeclineReason::Shape].map(|reason| {
            ThreadEvent::QuestionDeclined {
                reason,
                harness: "Claude Code".into(),
                host: None,
                subagent: None,
            }
        })
    );
}

#[tokio::test]
async fn a_control_withdrawal_settles_the_question_without_a_response() {
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        emit("question.ndjson"),
        json!({"wait_file":"withdraw"}),
        emit("question-withdrawn.ndjson"),
        modes::success(),
        offer("Continue.", "next"),
        started("next"),
        modes::success(),
    ])
    .await;
    replay.prompt(PROMPT);
    assert!(matches!(
        replay.event().await,
        ThreadEvent::UserMessage { .. }
    ));
    let ThreadEvent::QuestionRequested { id, .. } = replay.event().await else {
        panic!("expected a question");
    };
    std::fs::write(replay.directory.path().join("withdraw"), []).unwrap();
    assert_eq!(
        replay.event().await,
        ThreadEvent::QuestionResolved {
            id,
            outcome: QuestionOutcome::Withdrawn
        }
    );
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    replay.prompt("Continue.");
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}
