//! Put Stop between selecting recorder work and applying it.

use avcode_events::{
    PermissionOption, PermissionOptionId, PermissionOptionKind, PermissionOutcome, Question,
    QuestionOutcome, QuestionRequest, ToolCall, ToolCallId, ToolKind,
};

use crate::turn_stop::RecorderBoundary;

use super::*;

#[tokio::test]
async fn stop_precedes_a_selected_permission() {
    race_selected_decision(RecorderBoundary::Permission, permission_script()).await;
}

#[tokio::test]
async fn stop_precedes_a_selected_question() {
    let question = QuestionRequest {
        tool_call: None,
        subagent: None,
        title: None,
        questions: vec![Question {
            key: "q".into(),
            text: "Which?".into(),
            free_text: true,
            required: true,
            ..Question::default()
        }],
    };
    let script = Script::new().ask_question(Duration::ZERO, question);
    race_selected_decision(RecorderBoundary::Question, script).await;
}

async fn race_selected_decision(boundary: RecorderBoundary, script: Script) {
    let (engine, mut events, thread) = start_script(EngineConfig::default(), script).await;
    let (selected, resume) = engine.stops.gate_recorder(boundary);
    prompt(&engine, &thread, "go", 2);
    within(selected).await.unwrap();
    stop(&engine, &thread, 3);
    resume.send(()).unwrap();

    let entries = through_end(&mut events, &thread).await;
    let decision = entries
        .iter()
        .find(|entry| {
            matches!(
                (boundary, &entry.event),
                (
                    RecorderBoundary::Permission,
                    ThreadEvent::PermissionResolved {
                        outcome: PermissionOutcome::Cancelled,
                        ..
                    }
                ) | (
                    RecorderBoundary::Question,
                    ThreadEvent::QuestionResolved {
                        outcome: QuestionOutcome::TurnEnded,
                        ..
                    }
                )
            )
        })
        .expect("the selected decision was cancelled");
    let stops: Vec<_> = entries
        .iter()
        .filter(|entry| entry.event == ThreadEvent::TurnStopRequested)
        .collect();
    assert_eq!(stops.len(), 1);
    assert!(stops[0].seq < decision.seq, "{entries:?}");
}

#[tokio::test]
async fn a_failed_stop_save_answers_in_flight_and_queued_commands() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    drop(avcode_storage::Store::open(&path).unwrap());
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            r#"CREATE TRIGGER fail_stop BEFORE INSERT ON thread_log
           WHEN NEW.event_json = '{"type":"turn_stop_requested"}'
           BEGIN SELECT RAISE(ABORT, 'injected stop write failure'); END;"#,
        )
        .unwrap();
    let (engine, mut events, thread) = start_script(
        EngineConfig::default().database_path(path),
        permission_script(),
    )
    .await;
    prompt(&engine, &thread, "go", 2);
    let EngineEvent::Thread { entry, .. } = observe(&mut events, |event| {
        matches!(event, EngineEvent::Thread { entry, .. } if matches!(entry.event, ThreadEvent::PermissionRequest { .. }))
    }).await else { unreachable!() };
    let ThreadEvent::PermissionRequest { id, .. } = entry.event else {
        unreachable!()
    };
    let answer = |request, option| Command::AnswerPermission {
        thread: thread.clone(),
        id: id.clone(),
        outcome: PermissionOutcome::Selected {
            option: PermissionOptionId::new(option),
        },
        reviewed_through: Some(entry.seq),
        request: Some(RequestId(request)),
    };

    let (selected, resume) = engine.stops.gate_recorder(RecorderBoundary::Command);
    engine
        .answer_fixture_permission(answer(3, "allow"))
        .unwrap();
    within(selected).await.unwrap();
    stop(&engine, &thread, 4);
    engine.send(answer(5, "reject")).unwrap();
    stop(&engine, &thread, 6);
    for request in [4, 6] {
        observe(&mut events, |event| {
            matches!(event,
                EngineEvent::TurnStopAccepted { request: id, .. } if *id == RequestId(request)
            )
        })
        .await;
    }
    resume.send(()).unwrap();
    assert_save_failure_replies(&mut events, &thread).await;
}

async fn assert_save_failure_replies(events: &mut EngineEvents, thread: &ThreadId) {
    let mut rejected = std::collections::BTreeSet::new();
    let mut ended = false;
    while !ended || rejected.len() < 2 {
        let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .unwrap_or_else(|_| {
                panic!("save failed: {ended}, command replies received: {rejected:?}")
            })
            .unwrap();
        match event {
            EngineEvent::CommandRejected {
                request: Some(RequestId(id @ (3 | 5))),
                kind,
                ..
            } => {
                assert_eq!(kind, RejectionKind::Storage);
                assert!(rejected.insert(id));
            }
            EngineEvent::ThreadSaveFailed {
                thread: failed,
                reason,
            } if failed == *thread => {
                assert!(reason.contains("Could not save the turn"), "{reason}");
                assert!(reason.contains("injected stop write failure"), "{reason}");
                ended = true;
            }
            _ => {}
        }
    }
}

async fn start_script(config: EngineConfig, script: Script) -> (Engine, EngineEvents, ThreadId) {
    let (engine, mut events) = start(config.script("lifecycle-test", script)).unwrap();
    create(&engine, 1, None);
    let thread = started(&mut events, 1).await;
    (engine, events, thread)
}

fn permission_script() -> Script {
    let tool = ToolCallId::new("write");
    Script::new()
        .emit(
            Duration::ZERO,
            ThreadEvent::ToolCall(ToolCall::new(tool.clone(), "Write", ToolKind::Edit)),
        )
        .ask_permission(
            Duration::ZERO,
            tool,
            vec![
                PermissionOption {
                    id: PermissionOptionId::new("allow"),
                    label: "Allow".into(),
                    kind: PermissionOptionKind::AllowOnce,
                },
                PermissionOption {
                    id: PermissionOptionId::new("reject"),
                    label: "Reject".into(),
                    kind: PermissionOptionKind::RejectOnce,
                },
            ],
        )
}
