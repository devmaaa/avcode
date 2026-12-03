use std::sync::Mutex;
use std::time::Duration;

use avcode_events::{
    Command, DriverSpec, EngineEvent, PermissionMode, PermissionOptionId, PermissionOutcome,
    RequestId, StopReason,
};

use super::*;
use crate::{Engine, EngineEvents, start};

static ARCHIVED_WAKE: Mutex<Option<(ThreadId, oneshot::Sender<()>)>> = Mutex::new(None);

pub(super) fn skipped_archive(parent: &ThreadId) {
    let mut gate = ARCHIVED_WAKE.lock().unwrap();
    if gate.as_ref().is_some_and(|(thread, _)| thread == parent)
        && let Some((_, ready)) = gate.take()
    {
        let _ = ready.send(());
    }
}

#[tokio::test]
async fn restoring_a_parent_wakes_once_for_results_that_settled_during_archive() {
    let (engine, mut events) =
        start(crate::EngineConfig::default().script_delay_factor(0.)).unwrap();
    engine
        .send(Command::StartThread {
            choice: Default::default(),
            request: RequestId(1),
            driver: DriverSpec::Scripted {
                script: "delegation-wait".into(),
            },
            parent: None,
            working_directory: None,
            permission_mode: PermissionMode::FullAccess,
            initial_prompt: Some("Review".into()),
        })
        .unwrap();
    let root = find(&mut events, |event| match event {
        EngineEvent::ThreadStarted {
            request: Some(RequestId(1)),
            thread,
        } => Some(thread.id),
        _ => None,
    })
    .await;
    let (child, permission) = wait_for_idle_parent_and_child_permission(&mut events, &root).await;
    let (skipped, wait) = oneshot::channel();
    *ARCHIVED_WAKE.lock().unwrap() = Some((root.clone(), skipped));
    engine
        .send(Command::SetThreadArchived {
            thread: root.clone(),
            archived: true,
            request: None,
        })
        .unwrap();
    find(&mut events, |event| match event {
        EngineEvent::ThreadSummaryChanged { summary }
            if summary.info.id == root && summary.archived =>
        {
            Some(())
        }
        _ => None,
    })
    .await;
    engine
        .answer_fixture_permission(Command::AnswerPermission {
            reviewed_through: None,
            thread: child,
            id: permission,
            request: None,
            outcome: PermissionOutcome::Selected {
                option: PermissionOptionId::new("allow"),
            },
        })
        .unwrap();
    // Wait until the engine has removed the ready parent and skipped the wake.
    tokio::time::timeout(Duration::from_secs(10), wait)
        .await
        .unwrap()
        .unwrap();
    engine
        .send(Command::SetThreadArchived {
            thread: root.clone(),
            archived: false,
            request: None,
        })
        .unwrap();
    assert_one_wake(&engine, &mut events, root).await;
}

async fn wait_for_idle_parent_and_child_permission(
    events: &mut EngineEvents,
    root: &ThreadId,
) -> (ThreadId, avcode_events::PermissionId) {
    let mut idle = false;
    let mut permission = None;
    find(events, |event| {
        if let EngineEvent::Thread { thread, entry } = event {
            match entry.event {
                ThreadEvent::TurnEnd {
                    reason: StopReason::Completed,
                    ..
                } if thread == *root => {
                    idle = true;
                }
                ThreadEvent::PermissionRequest { id, .. } if thread != *root => {
                    permission = Some((thread, id));
                }
                _ => {}
            }
        }
        if idle { permission.take() } else { None }
    })
    .await
}

async fn assert_one_wake(engine: &Engine, events: &mut EngineEvents, root: ThreadId) {
    let mut opening = None;
    let mut end = None;
    find(events, |event| {
        if let EngineEvent::Thread { thread, entry } = event
            && thread == root
        {
            match entry.event {
                ThreadEvent::DelegationWakeChanged(wake) if wake.state == WakeState::Delivered => {
                    opening = Some(wake.turn.unwrap().0);
                }
                ThreadEvent::TurnEnd {
                    reason: StopReason::Completed,
                    ..
                } => {
                    end = Some(entry.seq);
                }
                _ => {}
            }
        }
        opening.zip(end).filter(|(opening, end)| opening < end)
    })
    .await;
    engine
        .send(Command::ReplayThread {
            thread: root.clone(),
            after: None,
            page: None,
            request: None,
        })
        .unwrap();
    let entries = find(events, |event| match event {
        EngineEvent::ThreadReplay {
            thread, entries, ..
        } if thread == root => Some(entries),
        _ => None,
    })
    .await;
    assert_eq!(
        entries
            .iter()
            .filter(|entry| matches!(entry.event, ThreadEvent::EngineMessage { .. }))
            .count(),
        1
    );
}

async fn find<T>(events: &mut EngineEvents, mut accept: impl FnMut(EngineEvent) -> Option<T>) -> T {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(found) = accept(events.recv().await.unwrap()) {
                return found;
            }
        }
    })
    .await
    .unwrap()
}
