//! Raw user-input and form replies at the Codex app-server boundary.

use super::*;
use avcode_events::{
    QuestionAnswer, QuestionDeclineReason, QuestionId, QuestionOutcome, QuestionRequest,
    QuestionResponse,
};

fn exact(id: Value, result: Value) -> Value {
    let mut response = json!({});
    response["id"] = id;
    response["result"] = result;
    json!({"expect_line": format!("{response}\n")})
}

pub(super) async fn next_question(replay: &mut Replay) -> (QuestionId, QuestionRequest) {
    loop {
        match replay.event().await {
            ThreadEvent::QuestionRequested { id, question } => return (id, question),
            ThreadEvent::TurnEnd { detail, .. } => panic!("expected a question, got {detail:?}"),
            _ => {}
        }
    }
}

pub(super) fn answer(replay: &Replay, id: QuestionId, key: &str, label: &str) {
    send(
        replay,
        id,
        vec![QuestionResponse {
            key: key.into(),
            selected: vec![label.into()],
            text: None,
        }],
    );
}

fn send(replay: &Replay, id: QuestionId, answers: Vec<QuestionResponse>) {
    replay
        .engine
        .send(Command::AnswerQuestion {
            thread: replay.thread.clone(),
            id,
            answer: QuestionAnswer::Answered { answers },
            request: Some(RequestId(22)),
        })
        .unwrap();
}

#[tokio::test]
async fn a_native_subagent_question_accepts_free_text_without_a_deadline() {
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        emit("question-native.ndjson"),
        exact(
            json!(29),
            json!({"answers":{"label":{"answers":["Reviewed"]}}}),
        ),
        emit("question-native-secret.ndjson"),
        exact(json!(30), json!({"answers":{}})),
        turn_end("turn-1", "completed"),
    ])
    .await;
    replay.prompt(PROMPT);
    let (id, question) = next_question(&mut replay).await;
    assert_eq!(question.subagent.as_deref(), Some("child-thread"));
    assert!(question.questions[0].free_text);
    let answers = vec![QuestionResponse {
        key: "label".into(),
        selected: Vec::new(),
        text: Some("Reviewed".into()),
    }];
    send(&replay, id.clone(), answers.clone());
    let log = replay.until_end().await;
    assert_eq!(end(&log, StopReason::Completed), None);
    assert!(log.contains(&ThreadEvent::QuestionResolved {
        id,
        outcome: QuestionOutcome::Answered { answers },
    }));
    assert!(log.contains(&ThreadEvent::QuestionDeclined {
        reason: QuestionDeclineReason::Secret,
        harness: "Codex".into(),
        host: None,
        subagent: Some("child-thread".into()),
    }));
}

#[tokio::test]
async fn a_form_returns_only_answered_fields_in_the_types_requested() {
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        emit("question-form.ndjson"),
        exact(
            json!("typed-form"),
            json!({"action":"accept","content":{
                "label":"Published","style":"short","enabled":true,"rating":4.25,"copies":2
            }}),
        ),
        turn_end("turn-1", "completed"),
    ])
    .await;
    replay.prompt(PROMPT);
    let (id, question) = next_question(&mut replay).await;
    assert_eq!(question.title.as_deref(), Some("Review the metadata"));
    assert_eq!(question.questions.len(), 6);
    assert!(
        !question
            .questions
            .iter()
            .find(|q| q.key == "extra")
            .unwrap()
            .required
    );
    let answers = [
        ("label", "Published", false),
        ("style", "short", true),
        ("enabled", "True", true),
        ("rating", "4.25", false),
        ("copies", "2", false),
    ]
    .into_iter()
    .map(|(key, value, selected)| QuestionResponse {
        key: key.into(),
        selected: if selected {
            vec![value.into()]
        } else {
            Vec::new()
        },
        text: (!selected).then(|| value.into()),
    })
    .collect::<Vec<_>>();
    let mut invalid = answers.clone();
    invalid[4].text = Some("2.5".into());
    send(&replay, id.clone(), invalid);
    assert!(matches!(
        next(&mut replay.events).await,
        EngineEvent::CommandRejected {
            request: Some(RequestId(22)),
            kind: avcode_events::RejectionKind::InvalidQuestionAnswer,
            ..
        }
    ));
    send(&replay, id.clone(), answers.clone());
    assert_eq!(
        replay.event().await,
        ThreadEvent::QuestionResolved {
            id,
            outcome: QuestionOutcome::Answered { answers }
        }
    );
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn secret_url_unsupported_and_unlinked_requests_receive_safe_declines() {
    let decline = json!({"action":"decline","content":null});
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        emit("question-unsafe.ndjson"),
        exact(json!(21), json!({"answers":{}})),
        exact(json!("url"), decline.clone()),
        exact(json!(22), decline.clone()),
        exact(json!(23), decline),
        exact(json!(24), json!({"answers":{}})),
        turn_end("turn-1", "completed"),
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
        "Synthetic hidden",
        "Private URL",
        "path-sentinel",
        "query-sentinel",
        "private-form-sentinel",
        "Unlinked content sentinel",
        "Unsupported form sentinel",
    ] {
        assert!(!saved.contains(marker), "{marker}");
    }
    use QuestionDeclineReason::*;
    let declines: Vec<_> = log
        .into_iter()
        .filter(|event| matches!(event, ThreadEvent::QuestionDeclined { .. }))
        .collect();
    assert_eq!(
        declines,
        [
            (Secret, None),
            (Link, Some("example.test")),
            (Secret, None),
            (Form, None),
            (OutsideTurn, None),
        ]
        .map(|(reason, host)| ThreadEvent::QuestionDeclined {
            reason,
            harness: "Codex".into(),
            host: host.map(str::to_owned),
            subagent: None,
        })
    );
}

#[tokio::test]
async fn an_app_server_withdrawal_gets_no_second_response() {
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        emit("question-form.ndjson"),
        json!({"wait_file":"withdraw"}),
        emit("question-withdrawn.ndjson"),
        turn_end("turn-1", "completed"),
        turn(4, "Continue."),
        turn_reply(4, "turn-2"),
        turn_end("turn-2", "completed"),
    ])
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
    replay.prompt("Continue.");
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn an_unlinked_childs_question_and_permission_are_declined_visibly() {
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        emit("requests-outside-turn.ndjson"),
        exact(json!(41), json!({"answers":{}})),
        exact(json!(42), json!({"decision":"decline"})),
        turn_end("turn-1", "completed"),
    ])
    .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(end(&events, StopReason::Completed), None);
    assert!(!events.iter().any(|event| matches!(
        event,
        ThreadEvent::QuestionRequested { .. } | ThreadEvent::PermissionRequest { .. }
    )));
    let notices: Vec<_> = events
        .iter()
        .filter_map(|event| {
            let ThreadEvent::ToolCall(call) = event else {
                return None;
            };
            Some(call)
        })
        .collect();
    assert!(events.contains(&ThreadEvent::QuestionDeclined {
        reason: QuestionDeclineReason::OutsideTurn,
        harness: "Codex".into(),
        host: None,
        subagent: None,
    }));
    assert_eq!(notices.len(), 1);
    let notices = serde_json::to_string(&notices).unwrap();
    assert!(
        notices.contains("command execution permission outside the running turn"),
        "{notices}"
    );
    assert!(!notices.contains("private"));
}

#[tokio::test]
async fn a_question_received_while_idle_leaves_a_sanitized_notice() {
    let gate = tempfile::NamedTempFile::new().unwrap();
    gate.as_file().lock().unwrap();
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        turn_end("turn-1", "completed"),
        json!({"lock":gate.path()}),
        frame(
            &json!({"id":"idle","method":"item/tool/requestUserInput","params":{
                "threadId":SESSION,"turnId":"turn-1","itemId":"idle-question",
                "questions":[{"id":"private","question":"Private token","isSecret":true}]
            }}),
        ),
        exact(json!("idle"), json!({"answers":{}})),
    ])
    .await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    gate.as_file().unlock().unwrap();
    assert_eq!(
        replay.event().await,
        ThreadEvent::QuestionDeclined {
            reason: QuestionDeclineReason::OutsideTurn,
            harness: "Codex".into(),
            host: None,
            subagent: None,
        }
    );
}

#[tokio::test]
async fn an_asynchronous_question_is_answerable_after_the_opening_turn_ends() {
    let text = "<send_user_message_question_reply>\n[{\"answer\":\"dev\",\"question\":\"Which branch should I use?\",\"questionItemId\":\"[\\\"request_user_input_async\\\",\\\"branch-question\\\",0]\"}]\n</send_user_message_question_reply>";
    let mut reply = turn(4, text);
    reply["expect"]["params"]["clientUserMessageId"] = json!("{{reply-id}}");
    let mut replay = Replay::start(&[
        turn(3, PROMPT), turn_reply(3, "turn-1"), emit("async-question.ndjson"),
        reply, turn_reply(4, "answer-turn"),
        frame(&json!({"method":"item/completed","params":{"threadId":SESSION,"turnId":"answer-turn","item":{
            "type":"userMessage","id":"answer","clientId":"{{reply-id}}"
        }}})),
        turn_end("answer-turn", "completed"),
    ]).await;
    replay.prompt(PROMPT);
    let (id, question) = next_question(&mut replay).await;
    assert!(id.is_asynchronous());
    assert_eq!(question.questions[0].options[1].label, "dev");
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    answer(&replay, id.clone(), "0", "dev");
    let events = replay.until_end().await;
    assert!(events.iter().any(
        |event| matches!(event, ThreadEvent::QuestionResolved { id: answered,
        outcome: QuestionOutcome::Answered { .. } } if answered == &id)
    ));
    assert!(events.iter().any(|event| matches!(
        event,
        ThreadEvent::EngineMessage {
            source: avcode_events::EngineMessageSource::AsyncQuestionAnswer,
            ..
        }
    )));
    assert!(
        events
            .iter()
            .all(|event| !matches!(event, ThreadEvent::EngineNotice { .. }))
    );
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn dismissing_an_asynchronous_question_while_idle_does_not_open_a_turn() {
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        emit("async-question.ndjson"),
        turn(4, "Continue."),
        turn_reply(4, "turn-2"),
        turn_end("turn-2", "completed"),
    ])
    .await;
    replay.prompt(PROMPT);
    let (id, _) = next_question(&mut replay).await;
    replay.until_end().await;
    replay
        .engine
        .send(Command::AnswerQuestion {
            thread: replay.thread.clone(),
            id: id.clone(),
            answer: QuestionAnswer::Declined,
            request: None,
        })
        .unwrap();
    loop {
        match replay.event().await {
            ThreadEvent::QuestionResolved {
                id: resolved,
                outcome: QuestionOutcome::Declined,
            } if resolved == id => {}
            ThreadEvent::EngineNotice { text } if text.contains("dismissal was saved") => break,
            ThreadEvent::TurnEnd { .. } => panic!("dismissing opened a new turn"),
            _ => {}
        }
    }
    replay.prompt("Continue.");
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn a_dismissal_steers_its_running_codex_turn_with_the_addressed_question() {
    let text = "<send_user_message_question_reply>\n[{\"answer\":\"The user declined to answer this question.\",\"question\":\"Which branch?\",\"questionItemId\":\"[\\\"request_user_input_async\\\",\\\"ask\\\",0]\"}]\n</send_user_message_question_reply>";
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        frame(&json!({"method":"item/completed","params":{"threadId":SESSION,"turnId":"turn-1",
            "item":{"id":"ask","type":"agentMessage","delivery":"async","text":"Which branch?",
                "questions":[{"title":"Which branch?","options":["main","dev"]}]}
        }})),
        expect("turn/steer", 4, json!({"threadId":SESSION,"expectedTurnId":"turn-1",
            "clientUserMessageId":"{{steer-receipt}}","input":[{"type":"text","text":text,"text_elements":[]}]
        })),
        frame(&json!({"id":4,"result":{"turnId":"turn-1"}})),
        frame(&json!({"method":"item/started","params":{"threadId":SESSION,"turnId":"turn-1",
            "item":{"id":"reply","type":"userMessage","clientId":"{{steer-receipt}}"}
        }})),
        turn_end("turn-1", "completed"),
    ]).await;
    replay.prompt(PROMPT);
    let (id, _) = next_question(&mut replay).await;
    replay
        .engine
        .send(Command::AnswerQuestion {
            request: None,
            thread: replay.thread.clone(),
            id: id.clone(),
            answer: QuestionAnswer::Declined,
        })
        .unwrap();
    let events = replay.until_end().await;
    assert!(
        events
            .iter()
            .any(|event| matches!(event, ThreadEvent::QuestionResolved {
        id: saved, outcome: QuestionOutcome::Declined,
    } if saved == &id))
    );
    assert!(
        events
            .iter()
            .all(|event| !matches!(event, ThreadEvent::EngineNotice { .. }))
    );
    assert_eq!(end(&events, StopReason::Completed), None);
}

#[tokio::test]
async fn a_repeated_async_completion_with_new_choices_withdraws_the_old_offer() {
    let completed = |option: &str| {
        frame(&json!({
            "method":"item/completed", "params":{"threadId":SESSION,"turnId":"turn-1",
                "item":{"id":"same-item","type":"agentMessage","delivery":"async",
                    "questions":[{"title":"Which branch?","options":[option]}]}}
        }))
    };
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        completed("old"),
        completed("old"),
        completed("new"),
        turn_end("turn-1", "completed"),
    ])
    .await;
    replay.prompt(PROMPT);
    let (first, question) = next_question(&mut replay).await;
    assert_eq!(question.questions[0].options[0].label, "old");
    let entries = replay.until_end().await;
    let changes: Vec<_> = entries
        .iter()
        .filter(|event| {
            matches!(
                event,
                ThreadEvent::QuestionRequested { .. } | ThreadEvent::QuestionResolved { .. }
            )
        })
        .collect();
    assert!(matches!(changes.as_slice(), [
        ThreadEvent::QuestionResolved { id, outcome: QuestionOutcome::Withdrawn },
        ThreadEvent::QuestionRequested { id: replacement, question },
    ] if id == &first && replacement != &first && question.questions[0].options[0].label == "new"));
}
