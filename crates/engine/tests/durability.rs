//! Durable threads exercised through the same handle as the app.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::Path;
use std::time::Duration;

use avcode_engine::{Engine, EngineConfig, EngineEvents, Script, start};

#[path = "durability/permissions.rs"]
mod permissions;
#[path = "durability/persistence.rs"]
mod persistence;
#[path = "durability/stop_save.rs"]
mod stop_save;
use avcode_events::{
    Command, DriverSpec, EngineEvent, PermissionId, PermissionMode, PermissionModeCause,
    PermissionOption, PermissionOptionId, PermissionOptionKind, PermissionOutcome,
    PermissionResolver, ReplayPage, RequestId, Seq, StopReason, ThreadEvent, ThreadId,
    ThreadLogEntry, ThreadLogPage, ThreadSummary, ToolCallId,
};

const WAIT: Duration = Duration::from_secs(10);

fn config(path: &Path) -> EngineConfig {
    let script = Script::new().stream_message(Duration::ZERO, "One small reply.", &[4]);
    EngineConfig::default()
        .database_path(path)
        .script("reply", script)
        .script_delay_factor(0.0)
}

fn permission_script() -> Script {
    Script::new()
        .ask_permission(
            Duration::ZERO,
            ToolCallId::new("edit"),
            vec![PermissionOption {
                id: PermissionOptionId::new("allow"),
                label: "Allow".into(),
                kind: PermissionOptionKind::AllowOnce,
            }],
        )
        .emit(
            Duration::ZERO,
            ThreadEvent::MessageChunk {
                text: "Edited".into(),
            },
        )
}

async fn next(events: &mut EngineEvents) -> EngineEvent {
    tokio::time::timeout(WAIT, async {
        loop {
            let event = events.recv().await;
            if !matches!(event, Some(EngineEvent::ThreadSummaryChanged { .. })) {
                break event;
            }
        }
    })
    .await
    .unwrap()
    .unwrap()
}

async fn create(
    engine: &Engine,
    events: &mut EngineEvents,
    request: u64,
    script: &str,
    parent: Option<ThreadId>,
) -> (ThreadId, ThreadLogEntry) {
    let request = RequestId(request);
    let _ = engine.send(Command::StartThread {
        choice: Default::default(),
        initial_prompt: None,
        request,
        driver: DriverSpec::Scripted {
            script: script.into(),
        },
        parent: parent.clone(),
        working_directory: None,
        permission_mode: PermissionMode::default(),
    });
    let EngineEvent::ThreadStarted {
        request: reply,
        thread,
    } = next(events).await
    else {
        panic!("expected a thread to start");
    };
    assert_eq!(reply, Some(request));
    assert_eq!(thread.parent, parent);
    let initial = live(events, &thread.id).await;
    assert!(matches!(
        initial.event,
        ThreadEvent::PermissionModeChanged { .. }
    ));
    (thread.id, initial)
}

fn prompt(engine: &Engine, thread: &ThreadId, text: &str) {
    let _ = engine.send(Command::SendPrompt {
        request: None,
        thread: thread.clone(),
        text: text.into(),
    });
}

async fn list(engine: &Engine, events: &mut EngineEvents) -> Vec<ThreadSummary> {
    let request = RequestId(5);
    let _ = engine.send(Command::ListThreads {
        include_archived: false,
        request,
    });
    let EngineEvent::ThreadList {
        request: reply,
        threads,
    } = next(events).await
    else {
        panic!("expected a thread list");
    };
    assert_eq!(reply, request);
    threads
}

async fn replay(
    engine: &Engine,
    events: &mut EngineEvents,
    thread: &ThreadId,
    after: Option<Seq>,
) -> Vec<ThreadLogEntry> {
    let _ = engine.send(Command::ReplayThread {
        page: None,
        request: None,
        thread: thread.clone(),
        after,
    });
    let EngineEvent::ThreadReplay {
        thread: from,
        entries,
        ..
    } = next(events).await
    else {
        panic!("expected the saved log");
    };
    assert_eq!(&from, thread);
    entries
}

async fn pages(
    engine: &Engine,
    events: &mut EngineEvents,
    thread: &ThreadId,
    after: Option<Seq>,
) -> Vec<ThreadLogEntry> {
    let mut before = None;
    let mut entries = Vec::new();
    loop {
        engine
            .send(Command::ReplayThread {
                thread: thread.clone(),
                after,
                request: Some(RequestId(2)),
                page: Some(ReplayPage {
                    before,
                    limit: 2,
                    forward: false,
                }),
            })
            .unwrap();
        let EngineEvent::ThreadReplayPage {
            thread: from,
            page:
                ThreadLogPage {
                    entries: page,
                    older_before,
                    gaps,
                    ..
                },
            ..
        } = next(events).await
        else {
            panic!("expected a replay page");
        };
        assert_eq!(&from, thread);
        assert!(gaps.is_empty());
        entries.extend(page.into_iter().rev());
        before = older_before;
        if before.is_none() {
            entries.reverse();
            return entries;
        }
    }
}

async fn live(events: &mut EngineEvents, thread: &ThreadId) -> ThreadLogEntry {
    let event = next(events).await;
    let EngineEvent::Thread {
        thread: from,
        entry,
    } = event
    else {
        panic!("expected a live log entry, got {event:?}");
    };
    assert_eq!(&from, thread);
    entry
}

async fn turn(events: &mut EngineEvents, thread: &ThreadId) -> Vec<ThreadLogEntry> {
    let mut entries = Vec::new();
    loop {
        let entry = live(events, thread).await;
        let ended = matches!(entry.event, ThreadEvent::TurnEnd { .. });
        entries.push(entry);
        if ended {
            return entries;
        }
    }
}

async fn ask(
    engine: &Engine,
    events: &mut EngineEvents,
    thread: &ThreadId,
    initial: ThreadLogEntry,
) -> (PermissionId, Vec<ThreadLogEntry>) {
    prompt(engine, thread, "Please edit.");
    let message = live(events, thread).await;
    assert!(matches!(message.event, ThreadEvent::UserMessage { .. }));
    let request = live(events, thread).await;
    let ThreadEvent::PermissionRequest { id, .. } = &request.event else {
        panic!("expected a permission request");
    };
    (id.clone(), vec![initial, message, request])
}

fn assert_log(entries: &[ThreadLogEntry], turns: usize) {
    let mut open = false;
    let mut ended = 0;
    for (index, entry) in entries.iter().enumerate() {
        assert_eq!(entry.seq, Seq(index as u64 + 1));
        match entry.event {
            ThreadEvent::UserMessage { .. } => {
                assert!(!open, "found a second message in an open turn");
                open = true;
            }
            ThreadEvent::TurnEnd { .. } => {
                assert!(open, "found a turn end without a message");
                open = false;
                ended += 1;
            }
            ThreadEvent::PermissionModeChanged { .. } => {}
            _ => assert!(open, "found a thread event outside a turn"),
        }
    }
    assert!(!open, "the last turn is still open");
    assert_eq!(ended, turns);
}

#[tokio::test]
async fn restart_lists_and_replays_the_tree_then_continues_numbering() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let (engine, mut events) = start(config(&path)).unwrap();
    let (root, root_mode) = create(&engine, &mut events, 1, "reply", None).await;
    let (child, child_mode) = create(&engine, &mut events, 2, "reply", Some(root.clone())).await;
    let (empty, empty_mode) = create(&engine, &mut events, 3, "reply", Some(root.clone())).await;

    prompt(&engine, &root, "\n  First\t message\nMore details");
    let mut root_log = vec![root_mode];
    root_log.extend(turn(&mut events, &root).await);
    prompt(&engine, &root, "Second message");
    root_log.extend(turn(&mut events, &root).await);
    prompt(&engine, &child, "Child message");
    let mut child_log = vec![child_mode];
    child_log.extend(turn(&mut events, &child).await);

    let before = list(&engine, &mut events).await;
    assert_eq!(before.len(), 3);
    let parent = before.iter().find(|thread| thread.info.id == root).unwrap();
    assert_eq!(parent.title, "First message");
    assert!(parent.created_at_ms > 0 && parent.updated_at_ms >= parent.created_at_ms);
    assert_eq!(
        before
            .iter()
            .find(|thread| thread.info.id == empty)
            .unwrap()
            .title,
        "New thread"
    );
    drop(engine);

    let (engine, mut events) = start(config(&path)).unwrap();
    assert_eq!(list(&engine, &mut events).await, before);
    assert_eq!(replay(&engine, &mut events, &root, None).await, root_log);
    assert_eq!(replay(&engine, &mut events, &child, None).await, child_log);
    assert_eq!(
        replay(&engine, &mut events, &empty, None).await,
        [empty_mode]
    );
    let last = root_log.last().unwrap().seq;
    prompt(&engine, &root, "Continued");
    let continued = turn(&mut events, &root).await;
    assert_eq!(continued[0].seq, last.next());
    assert_eq!(
        replay(&engine, &mut events, &root, Some(last)).await,
        continued
    );
    root_log.extend(continued);
    assert_log(&root_log, 3);
}

#[tokio::test]
async fn restart_closes_the_interrupted_turn_and_its_permission_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let config = || config(&path).script("permission", permission_script());
    let (engine, mut events) = start(config()).unwrap();
    let (thread, initial) = create(&engine, &mut events, 1, "permission", None).await;
    let (id, before) = ask(&engine, &mut events, &thread, initial).await;
    drop(engine);

    let (engine, mut events) = start(config()).unwrap();
    let summaries = list(&engine, &mut events).await;
    assert_eq!(summaries.len(), 1);
    assert_eq!(
        summaries[0].activity,
        avcode_events::ThreadActivity::Interrupted
    );
    assert!(summaries[0].pending_permissions.is_empty());
    assert!(summaries[0].turn_started_at_ms.is_none());
    let after = replay(&engine, &mut events, &thread, None).await;
    assert_eq!(&after[..before.len()], before);
    assert_eq!(
        after[3].event,
        ThreadEvent::PermissionResolved {
            id,
            outcome: PermissionOutcome::Cancelled,
            by: PermissionResolver::Person,
        }
    );
    assert!(
        matches!(&after[4].event, ThreadEvent::TurnEnd { reason: StopReason::Interrupted, detail: Some(detail), .. }
        if detail.contains("interrupted"))
    );
    assert_log(&after, 1);
    drop(engine);

    let (engine, mut events) = start(config()).unwrap();
    assert_eq!(replay(&engine, &mut events, &thread, None).await, after);
}

#[tokio::test]
async fn a_prompt_continues_after_the_startup_repair() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let (engine, mut events) =
        start(config(&path).script("permission", permission_script())).unwrap();
    let (thread, initial) = create(&engine, &mut events, 1, "permission", None).await;
    let (_, before) = ask(&engine, &mut events, &thread, initial).await;
    drop(engine);

    let script = Script::new().stream_message(Duration::ZERO, "resumed", &[7]);
    let (engine, mut events) = start(config(&path).script("permission", script)).unwrap();
    prompt(&engine, &thread, "Continue.");
    let continued = turn(&mut events, &thread).await;
    let entries = replay(&engine, &mut events, &thread, None).await;
    assert_eq!(&entries[..before.len()], before);
    assert_eq!(&entries[before.len() + 2..], continued);
    assert!(matches!(
        entries[before.len() + 1].event,
        ThreadEvent::TurnEnd {
            reason: StopReason::Interrupted,
            ..
        }
    ));
    assert_log(&entries, 2);
}

#[tokio::test]
async fn a_locked_append_stops_the_turn_without_publishing_unsaved_entries() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let (engine, mut events) =
        start(config(&path).script("permission", permission_script())).unwrap();
    let (thread, initial) = create(&engine, &mut events, 1, "permission", None).await;
    let (id, before) = ask(&engine, &mut events, &thread, initial).await;

    let mut other = rusqlite::Connection::open(&path).unwrap();
    let lock = other
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    let _ = engine.answer_fixture_permission(Command::AnswerPermission {
        reviewed_through: None,
        request: None,
        thread: thread.clone(),
        id: id.clone(),
        outcome: PermissionOutcome::Selected {
            option: PermissionOptionId::new("allow"),
        },
    });

    let event = next(&mut events).await;
    assert!(
        matches!(event, EngineEvent::ThreadSaveFailed { thread: of, reason }
        if of == thread && reason.contains("locked"))
    );
    let summary = list(&engine, &mut events).await.remove(0);
    assert_eq!(summary.activity, avcode_events::ThreadActivity::Failed);
    assert!(summary.pending_permissions.is_empty());
    assert!(summary.turn_started_at_ms.is_none());
    lock.rollback().unwrap();

    let disk = avcode_storage::Store::open(&path).unwrap();
    assert_eq!(disk.read_after(&thread, None).unwrap(), before);
    drop(disk);
    assert_eq!(replay(&engine, &mut events, &thread, None).await, before);
    drop(engine);
    let (engine, mut events) = start(config(&path)).unwrap();
    let repaired = replay(&engine, &mut events, &thread, None).await;
    assert_eq!(&repaired[..before.len()], before);
    assert_eq!(
        repaired[3].event,
        ThreadEvent::PermissionResolved {
            id,
            outcome: PermissionOutcome::Cancelled,
            by: PermissionResolver::Person,
        }
    );
    assert_log(&repaired, 1);
}

#[tokio::test]
async fn a_saved_thread_rebuilds_grants_and_resumes_its_effective_mode() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let (engine, mut events) = start(config(&path)).unwrap();
    let (thread, _) = create(&engine, &mut events, 1, "permission", None).await;
    prompt(&engine, &thread, "Grant the report command.");
    loop {
        let entry = live(&mut events, &thread).await;
        if let ThreadEvent::PermissionRequest {
            id, grant: Some(_), ..
        } = entry.event
        {
            let _ = engine.answer_fixture_permission(Command::AnswerPermission {
                reviewed_through: None,
                request: None,
                thread: thread.clone(),
                id,
                outcome: PermissionOutcome::Selected {
                    option: PermissionOptionId::new("always"),
                },
            });
            break;
        }
    }
    turn(&mut events, &thread).await;
    drop(engine);

    let (engine, mut events) = start(config(&path)).unwrap();
    let _ = engine.send(Command::SetPermissionMode {
        request: None,
        thread: thread.clone(),
        mode: PermissionMode::FullAccess,
    });
    assert_eq!(
        live(&mut events, &thread).await.event,
        ThreadEvent::PermissionModeWaiting {
            requested: PermissionMode::FullAccess,
        }
    );
    prompt(&engine, &thread, "Use the saved grant in Full access.");
    assert!(turn(&mut events, &thread).await.iter().any(|entry| matches!(&entry.event,
        ThreadEvent::PermissionResolved { by: PermissionResolver::Grant, outcome: PermissionOutcome::Selected { option }, .. }
        if option == &PermissionOptionId::new("allow")
    )));
    let _ = engine.send(Command::SetPermissionMode {
        request: None,
        thread: thread.clone(),
        mode: PermissionMode::ReadOnly,
    });
    assert!(matches!(
        live(&mut events, &thread).await.event,
        ThreadEvent::PermissionModeChanged {
            effective: PermissionMode::ReadOnly,
            ..
        }
    ));
    drop(engine);

    let (engine, mut events) = start(config(&path)).unwrap();
    assert_eq!(
        list(&engine, &mut events).await[0].permission_mode,
        PermissionMode::ReadOnly
    );
    prompt(&engine, &thread, "Ask for the same command in Read only.");
    assert!(turn(&mut events, &thread).await.iter().any(|entry| matches!(&entry.event,
        ThreadEvent::PermissionResolved { by: PermissionResolver::Mode, outcome: PermissionOutcome::Selected { option }, .. }
        if option == &PermissionOptionId::new("reject")
    )));
}

#[tokio::test]
async fn a_saved_child_is_listed_and_replayed_with_its_current_parent_limit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let (engine, mut events) = start(config(&path)).unwrap();
    let (parent, _) = create(&engine, &mut events, 1, "reply", None).await;
    let (child, initial) = create(&engine, &mut events, 2, "reply", Some(parent.clone())).await;
    drop(engine);

    let (engine, mut events) = start(config(&path)).unwrap();
    let _ = engine.send(Command::SetPermissionMode {
        request: None,
        thread: parent.clone(),
        mode: PermissionMode::ReadOnly,
    });
    assert!(matches!(
        live(&mut events, &parent).await.event,
        ThreadEvent::PermissionModeChanged {
            effective: PermissionMode::ReadOnly,
            ..
        }
    ));
    let child_summary = list(&engine, &mut events)
        .await
        .into_iter()
        .find(|summary| summary.info.id == child)
        .unwrap();
    assert_eq!(child_summary.permission_mode, PermissionMode::ReadOnly);
    let entries = replay(&engine, &mut events, &child, None).await;
    assert_eq!(entries[0], initial);
    assert_eq!(
        entries[1].event,
        ThreadEvent::PermissionModeChanged {
            requested: PermissionMode::Ask,
            effective: PermissionMode::ReadOnly,
            cause: PermissionModeCause::Parent,
        }
    );
    assert_eq!(replay(&engine, &mut events, &child, None).await, entries);
}
