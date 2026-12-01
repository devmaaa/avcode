use avcode_events::{PermissionId, PermissionOptionId, PermissionOutcome};

use super::*;

async fn pending(events: &mut EngineEvents) -> PermissionId {
    let event = observe(events, |event| {
        matches!(
            event,
            EngineEvent::Thread {
                entry: ThreadLogEntry {
                    event: ThreadEvent::PermissionRequest { .. },
                    ..
                },
                ..
            }
        )
    })
    .await;
    let EngineEvent::Thread {
        entry:
            ThreadLogEntry {
                event: ThreadEvent::PermissionRequest { id, .. },
                ..
            },
        ..
    } = event
    else {
        unreachable!();
    };
    id
}

fn answer(engine: &Engine, thread: &ThreadId, id: PermissionId, request: u64) {
    engine
        .send(Command::AnswerPermission {
            thread: thread.clone(),
            id,
            request: Some(RequestId(request)),
            outcome: PermissionOutcome::Selected {
                option: PermissionOptionId::new("allow"),
            },
        })
        .unwrap();
}

#[tokio::test]
async fn a_late_tool_title_updates_the_pending_permission_summary() {
    let (engine, mut events) = start(make_engine_config()).unwrap();
    create(&engine, 1, None);
    let thread = started(&mut events, 1).await;
    prompt(&engine, &thread, "late tool title", 2);
    let id = pending(&mut events).await;
    for title in ["Tool call", "Read notes"] {
        observe(&mut events, |event| matches!(event, EngineEvent::ThreadSummaryChanged { summary } if summary.info.id == thread && summary.pending_permissions.iter().any(|pending| pending.id == id && pending.title == title))).await;
    }
    answer(&engine, &thread, id, 3);
    let _ = through_end(&mut events, &thread).await;
}

#[tokio::test]
async fn a_late_answer_cannot_match_the_next_turns_identical_options() {
    let (engine, mut events) = start(make_engine_config()).unwrap();
    create(&engine, 1, None);
    let thread = started(&mut events, 1).await;
    prompt(&engine, &thread, "ask", 2);
    let first = pending(&mut events).await;
    answer(&engine, &thread, first.clone(), 3);
    let _ = through_end(&mut events, &thread).await;

    prompt(&engine, &thread, "ask", 4);
    let second = pending(&mut events).await;
    assert_ne!(first, second);
    answer(&engine, &thread, first, 5);
    observe(&mut events, |event| {
        matches!(
            event,
            EngineEvent::CommandRejected {
                request: Some(RequestId(5)),
                kind: RejectionKind::PermissionNotWaiting,
                ..
            }
        )
    })
    .await;
    answer(&engine, &thread, second.clone(), 6);
    let entries = through_end(&mut events, &thread).await;
    assert!(
        matches!(&entries[..], [ThreadLogEntry { event: ThreadEvent::PermissionResolved { id, outcome: PermissionOutcome::Selected { .. }, .. }, .. }, ThreadLogEntry { event: ThreadEvent::TurnEnd { reason: StopReason::Completed, .. }, .. }] if id == &second)
    );
}

#[tokio::test]
async fn a_failed_turn_settles_a_pending_permission_after_an_unknown_entry() {
    let (engine, mut events) = start(make_engine_config()).unwrap();
    create(&engine, 1, None);
    let thread = started(&mut events, 1).await;
    prompt(&engine, &thread, "unknown failure", 2);
    let id = pending(&mut events).await;
    let entries = through_end(&mut events, &thread).await;
    assert!(matches!(&entries[..], [
        ThreadLogEntry { event: ThreadEvent::Unknown, .. },
        ThreadLogEntry { event: ThreadEvent::PermissionResolved { id: resolved, outcome: PermissionOutcome::Cancelled, .. }, .. },
        ThreadLogEntry { event: ThreadEvent::TurnEnd { reason: StopReason::Failed, .. }, .. },
    ] if resolved == &id));
}
