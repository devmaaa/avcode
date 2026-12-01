//! The add-only question wire format, including messages with omitted fields.

#![allow(clippy::unwrap_used, clippy::panic)]

use avcode_events::{
    Command, DriverSpec, PendingQuestionSummary, QuestionAnswer, QuestionDeclineReason, QuestionId,
    QuestionOutcome, QuestionRequest, QuestionResponse, RequestId, Seq, ThreadActivity,
    ThreadEvent, ThreadId, ThreadInfo, ThreadSummary,
};
use serde_json::{Value, json};

fn answer() -> QuestionResponse {
    QuestionResponse {
        key: "checks".into(),
        selected: vec!["Tests".into()],
        text: Some("Docs".into()),
    }
}

#[test]
fn question_request_and_person_command_have_pinned_json() {
    let raw = json!({
        "type": "question_requested", "id": "q3", "tool_call": "tool-1", "subagent": "child-1",
        "title": "Review checks",
        "questions": [{
            "key": "checks", "header": "Checks", "text": "Which checks?",
            "options": [{"label": "Tests", "description": "Run the test suite"}],
            "multi_select": true, "free_text": true, "required": true
        }]
    });
    let event: ThreadEvent = serde_json::from_value(raw.clone()).unwrap();
    let ThreadEvent::QuestionRequested { id, question } = &event else {
        panic!("expected a question request");
    };
    assert_eq!(*id, QuestionId("q3".into()));
    assert_eq!(question.questions[0].options[0].label, "Tests");
    assert_eq!(serde_json::to_value(event).unwrap(), raw);

    let command = Command::AnswerQuestion {
        thread: ThreadId::new("root"),
        id: QuestionId("q3".into()),
        answer: QuestionAnswer::Answered {
            answers: vec![answer()],
        },
        request: Some(RequestId(7)),
    };
    assert_eq!(
        serde_json::to_value(&command).unwrap(),
        json!({
            "type": "answer_question", "thread": "root", "id": "q3", "request": 7,
            "answer": {"type": "answered", "answers": [{"key": "checks", "selected": ["Tests"], "text": "Docs"}]}
        })
    );
    let declined =
        json!({"type":"answer_question","thread":"root","id":"q3","answer":{"type":"declined"}});
    assert_eq!(
        serde_json::to_value(serde_json::from_value::<Command>(declined.clone()).unwrap()).unwrap(),
        declined
    );
}

#[test]
fn every_question_resolution_has_pinned_json() {
    for (outcome, wire) in [
        (
            QuestionOutcome::Answered {
                answers: vec![answer()],
            },
            json!({"type":"answered","answers":[{"key":"checks","selected":["Tests"],"text":"Docs"}]}),
        ),
        (QuestionOutcome::Declined, json!({"type":"declined"})),
        (QuestionOutcome::Withdrawn, json!({"type":"withdrawn"})),
        (QuestionOutcome::TurnEnded, json!({"type":"turn_ended"})),
        (QuestionOutcome::Interrupted, json!({"type":"interrupted"})),
    ] {
        let expected = json!({"type":"question_resolved","id":"q3","outcome":wire});
        let event = ThreadEvent::QuestionResolved {
            id: QuestionId("q3".into()),
            outcome,
        };
        assert_eq!(serde_json::to_value(&event).unwrap(), expected);
        assert_eq!(
            serde_json::from_value::<ThreadEvent>(expected).unwrap(),
            event
        );
    }
}

#[test]
fn every_question_decline_reason_has_pinned_json() {
    use QuestionDeclineReason::*;

    for (reason, harness, host, subagent, expected) in [
        (
            Secret,
            "Claude Code",
            None,
            None,
            json!({"type":"question_declined","reason":"secret","harness":"Claude Code"}),
        ),
        (
            Link,
            "Codex",
            Some("example.test"),
            Some("child-1"),
            json!({"type":"question_declined","reason":"link","harness":"Codex","host":"example.test","subagent":"child-1"}),
        ),
        (
            Link,
            "Codex",
            None,
            None,
            json!({"type":"question_declined","reason":"link","harness":"Codex"}),
        ),
        (
            Form,
            "Antigravity",
            None,
            None,
            json!({"type":"question_declined","reason":"form","harness":"Antigravity"}),
        ),
        (
            Shape,
            "Claude Code",
            None,
            None,
            json!({"type":"question_declined","reason":"shape","harness":"Claude Code"}),
        ),
        (
            OutsideTurn,
            "Codex",
            None,
            None,
            json!({"type":"question_declined","reason":"outside_turn","harness":"Codex"}),
        ),
        (
            Unknown,
            "Codex",
            None,
            None,
            json!({"type":"question_declined","reason":"unknown","harness":"Codex"}),
        ),
    ] {
        let event = ThreadEvent::QuestionDeclined {
            reason,
            harness: harness.into(),
            host: host.map(str::to_owned),
            subagent: subagent.map(str::to_owned),
        };
        assert_eq!(serde_json::to_value(&event).unwrap(), expected);
        assert_eq!(decode(expected), event);
    }
    assert!(matches!(
        decode(json!({"type":"question_declined","reason":"future","harness":"Codex"})),
        ThreadEvent::QuestionDeclined {
            reason: Unknown,
            ..
        }
    ));
}

#[test]
fn question_summary_and_missing_fields_are_compatible() {
    let mut summary = ThreadSummary::new(
        ThreadInfo {
            id: ThreadId::new("root"),
            parent: None,
            driver: DriverSpec::Claude,
        },
        "Root".into(),
        20,
    );
    let old_summary = serde_json::to_value(&summary).unwrap();
    summary.activity = ThreadActivity::WaitingForQuestion;
    summary.pending_questions.push(PendingQuestionSummary {
        id: QuestionId("q3".into()),
        title: "Review checks".into(),
        seq: Seq(3),
        subagent: Some("child-1".into()),
    });
    let wire = serde_json::to_value(&summary).unwrap();
    assert_eq!(wire["activity"], "waiting_for_question");
    assert_eq!(
        wire["pending_questions"],
        json!([{
            "id":"q3","title":"Review checks","seq":3,"subagent":"child-1"
        }])
    );
    assert_eq!(
        serde_json::from_value::<ThreadSummary>(wire).unwrap(),
        summary
    );
    assert!(
        serde_json::from_value::<ThreadSummary>(old_summary)
            .unwrap()
            .pending_questions
            .is_empty()
    );
    assert_eq!(
        decode(json!({"type":"question_requested"})),
        ThreadEvent::QuestionRequested {
            id: QuestionId::default(),
            question: QuestionRequest::default(),
        }
    );
    assert_eq!(
        decode(json!({"type":"question_resolved","outcome":{"type":"future"}})),
        ThreadEvent::QuestionResolved {
            id: QuestionId::default(),
            outcome: QuestionOutcome::Unknown
        }
    );
    assert!(matches!(
        serde_json::from_value::<Command>(json!({"type":"answer_question"})).unwrap(),
        Command::AnswerQuestion {
            answer: QuestionAnswer::Unknown,
            request: None,
            ..
        }
    ));
}

fn decode(value: Value) -> ThreadEvent {
    serde_json::from_value(value).unwrap()
}
