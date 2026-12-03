use avcode_events::{
    DriverSpec, EngineEvent, PermissionMode, PermissionModeCause, Seq, ThreadEvent, ThreadId,
    ThreadInfo, ThreadLogEntry, ToolCallId,
};
use avcode_storage::ThreadRecord;
use tokio::sync::oneshot;

use super::*;

fn record(id: &ThreadId) -> ThreadRecord {
    ThreadRecord {
        info: ThreadInfo {
            id: id.clone(),
            parent: None,
            driver: DriverSpec::Scripted {
                script: "tour".into(),
            },
        },
        harness_session_id: None,
        title: avcode_storage::UNTITLED.into(),
        model: None,
        working_directory: None,
        permission_mode: Default::default(),
        created_at_ms: 1,
        updated_at_ms: 1,
        projection: Default::default(),
    }
}

fn work(id: ThreadId, seq: Seq) -> (Append, oneshot::Receiver<Result<(), LogError>>) {
    let (ack, reply) = oneshot::channel();
    let entries = vec![ThreadLogEntry {
        seq,
        time_ms: 1,
        event: ThreadEvent::MessageChunk {
            text: id.to_string(),
        },
    }];
    (
        Append {
            thread: id,
            entries,
            checkpoints: Vec::new(),
            live: true,
            end: None,
            assignment: None,
            ack,
        },
        reply,
    )
}

#[test]
fn a_rejected_append_does_not_poison_another_threads_batch() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::open(directory.path().join("threads.sqlite")).unwrap();
    let invalid = ThreadId::new("invalid");
    let healthy = ThreadId::new("healthy");
    for id in [&invalid, &healthy] {
        store.create_thread(&record(id)).unwrap();
    }
    let (events, mut published) = crate::event_delivery::channel();
    let mut backend = Backend::new(Tables::Disk(store), events);
    let (bad, mut bad_reply) = work(invalid.clone(), Seq(2));
    let (good, mut good_reply) = work(healthy.clone(), Seq(1));

    commit(&mut backend, vec![bad, good]);

    assert!(bad_reply.try_recv().unwrap().is_err());
    assert!(good_reply.try_recv().unwrap().is_ok());
    assert!(backend.read_after(&invalid, None).unwrap().is_empty());
    let saved = backend.read_after(&healthy, None).unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(
        published.try_recv().unwrap(),
        EngineEvent::Thread {
            thread: healthy,
            entry: saved[0].clone(),
        }
    );
    assert!(published.try_recv().is_none());
}

#[test]
fn mode_changes_check_only_the_subtree_and_update_an_unopened_child() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::open(directory.path().join("threads.sqlite")).unwrap();
    let root = ThreadId::new("root");
    let child = ThreadId::new("child");
    let unrelated = ThreadId::new("unrelated");
    store.create_thread(&record(&root)).unwrap();
    let mut child_record = record(&child);
    child_record.info.parent = Some(root.clone());
    store.create_thread(&child_record).unwrap();
    store.create_thread(&record(&unrelated)).unwrap();
    let (events, mut published) = crate::event_delivery::channel();
    let mut backend = Backend::new(Tables::Disk(store), events);
    let (mut work, mut reply) = work(root.clone(), Seq::FIRST);
    work.entries[0].event = ThreadEvent::PermissionModeChanged {
        requested: PermissionMode::ReadOnly,
        effective: PermissionMode::ReadOnly,
        cause: PermissionModeCause::Person,
    };

    let before = backend
        .before_append(work.entries.iter().map(|entry| (&root, entry)))
        .unwrap();
    assert_eq!(before.len(), 2);
    assert!(before.contains_key(&root) && before.contains_key(&child));
    commit(&mut backend, vec![work]);
    assert!(reply.try_recv().unwrap().is_ok());
    let updates: std::collections::HashSet<_> = std::iter::from_fn(|| published.try_recv())
        .filter_map(|event| match event {
            EngineEvent::ThreadSummaryChanged { summary } => {
                assert_eq!(summary.permission_mode, PermissionMode::ReadOnly);
                Some(summary.info.id)
            }
            _ => None,
        })
        .collect();
    assert_eq!(updates, [root, child].into());
}

#[test]
fn disk_append_publishes_the_committed_preview_without_rebuilding_it() {
    use super::super::updates::PREVIEW_REBUILDS;
    use avcode_events::{ToolCall, ToolCallId, ToolKind};

    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::open(directory.path().join("threads.sqlite")).unwrap();
    let id = ThreadId::new("preview");
    store.create_thread(&record(&id)).unwrap();
    let (events, mut published) = crate::event_delivery::channel();
    let mut backend = Backend::new(Tables::Disk(store), events);
    let (mut input, mut reply) = work(id, Seq::FIRST);
    let mut tool = ToolCall::new(ToolCallId::new("edit"), "Edit", ToolKind::Edit);
    tool.raw_input = Some("x".repeat(80_000));
    input.entries[0].event = ThreadEvent::ToolCall(tool);
    PREVIEW_REBUILDS.with(|count| count.set(0));

    commit(&mut backend, vec![input]);

    assert!(reply.try_recv().unwrap().is_ok());
    assert!(
        matches!(published.try_recv(), Some(EngineEvent::Thread { entry, .. })
        if matches!(&entry.event, ThreadEvent::ToolCall(call) if call.payload.raw_input_at == Some(Seq::FIRST)))
    );
    assert_eq!(PREVIEW_REBUILDS.with(std::cell::Cell::get), 0);
}

#[tokio::test]
async fn unread_tool_events_do_not_block_commits_or_list_replies() {
    use avcode_events::{ReplayPage, RequestId, ToolCall, ToolCallId, ToolKind};

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let busy = ThreadId::new("busy");
    let other = ThreadId::new("other");
    {
        let mut store = Store::open(&path).unwrap();
        for id in [&busy, &other] {
            store.create_thread(&record(id)).unwrap();
        }
    }
    let (events, mut published) = crate::event_delivery::channel();
    let (store, _, worker) =
        super::super::ThreadStore::start(StorageConfig::Disk(path), events.clone()).unwrap();
    store.list(RequestId(3), false).await.unwrap();
    for index in 0..100_000 {
        events.publish_from_writer(EngineEvent::Thread {
            thread: busy.clone(),
            entry: ThreadLogEntry {
                seq: Seq(index as u64 + 1),
                time_ms: 1,
                event: ThreadEvent::ToolCall(ToolCall::new(
                    ToolCallId::new(index.to_string()),
                    "Read",
                    ToolKind::Read,
                )),
            },
        });
    }
    let saved = saved_decisions();
    let result = tokio::time::timeout(Duration::from_secs(1), async {
        store.append_batch(&other, &saved, true).await?;
        events
            .publish(EngineEvent::PromptAccepted {
                thread: other.clone(),
                request: RequestId(4),
                seq: Seq::FIRST,
            })
            .await;
        Ok::<(), LogError>(())
    })
    .await;
    result
        .expect("the writer waited for the event reader")
        .unwrap();
    assert_eq!(published.try_recv(), Some(EngineEvent::ThreadStreamLagged));
    assert!(matches!(
        published.try_recv(),
        Some(EngineEvent::PromptAccepted {
            request: RequestId(4),
            ..
        })
    ));
    assert!(published.try_recv().is_none());

    store.list(RequestId(5), false).await.unwrap();
    let Some(EngineEvent::ThreadList {
        request: RequestId(5),
        threads,
    }) = published.try_recv()
    else {
        panic!("expected a current list after the lag notice");
    };
    let summary = threads.iter().find(|row| row.info.id == other).unwrap();
    assert_eq!(summary.pending_permissions.len(), 1);
    assert_eq!(summary.pending_questions.len(), 1);
    store
        .replay_page(
            &other,
            None,
            ReplayPage {
                before: None,
                limit: 10,
                forward: true,
            },
            Some(RequestId(6)),
        )
        .await
        .unwrap();
    let Some(EngineEvent::ThreadReplayPage {
        request: Some(RequestId(6)),
        page,
        ..
    }) = published.try_recv()
    else {
        panic!("expected the current thread log after the lag notice");
    };
    assert_eq!(page.entries, saved);
    drop(worker);
}

fn saved_decisions() -> Vec<ThreadLogEntry> {
    use avcode_events::{PermissionId, Question, QuestionId, QuestionRequest};

    [
        ThreadEvent::UserMessage {
            text: "Review these decisions.".into(),
        },
        ThreadEvent::PermissionRequest {
            id: PermissionId::new("permission"),
            tool_call: ToolCallId::new("read"),
            options: vec![],
            grant: None,
            subagent: None,
            target: None,
        },
        ThreadEvent::QuestionRequested {
            id: QuestionId("question".into()),
            question: QuestionRequest {
                questions: vec![Question {
                    key: "choice".into(),
                    text: "Which option?".into(),
                    free_text: true,
                    ..Question::default()
                }],
                ..QuestionRequest::default()
            },
        },
    ]
    .into_iter()
    .enumerate()
    .map(|(index, event)| ThreadLogEntry {
        seq: Seq(index as u64 + 1),
        time_ms: 1,
        event,
    })
    .collect::<Vec<_>>()
}

#[test]
fn shutdown_drains_appends_already_submitted_to_storage() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let id = ThreadId::new("queued");
    {
        let mut store = Store::open(&path).unwrap();
        store.create_thread(&record(&id)).unwrap();
    }
    let (events, _published) = crate::event_delivery::channel();
    let (sender, inbox) = mpsc::channel(1);
    let (worker, _) = StorageThread::start(
        StorageConfig::Disk(path.clone()),
        sender.clone(),
        inbox,
        events,
        None,
    )
    .unwrap();
    let (entered, reached) = std::sync::mpsc::channel();
    let (release, blocked) = std::sync::mpsc::channel();
    assert!(
        sender
            .try_send(Work::Operation(Box::new(move |_| {
                entered.send(()).unwrap();
                blocked.recv().unwrap();
            })))
            .is_ok()
    );
    reached.recv_timeout(Duration::from_secs(1)).unwrap();
    let (append, mut persisted) = work(id.clone(), Seq::FIRST);
    assert!(sender.try_send(Work::Append(append)).is_ok());

    let stopping = worker.stopping.clone();
    let shutdown = thread::spawn(move || drop(worker));
    while !stopping.load(Ordering::Acquire) {
        thread::yield_now();
    }
    release.send(()).unwrap();
    shutdown.join().unwrap();

    assert_eq!(persisted.try_recv().unwrap(), Ok(()));
    assert_eq!(
        Store::open(path)
            .unwrap()
            .read_after(&id, None)
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn unreadable_driver_metadata_leaves_both_threads_available() {
    use crate::{EngineConfig, start};
    use avcode_events::{Command, RejectionKind, RequestId};

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let damaged = ThreadId::new("damaged");
    let healthy = ThreadId::new("healthy");
    {
        let mut store = Store::open(&path).unwrap();
        for id in [&damaged, &healthy] {
            let (append, _) = work(id.clone(), Seq::FIRST);
            store
                .create_thread_with_entries(&record(id), &append.entries)
                .unwrap();
        }
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(
            "PRAGMA ignore_check_constraints = ON;
            UPDATE threads SET driver_json = '{broken' WHERE id = 'damaged';",
        )
        .unwrap();
    }
    let (engine, mut events) = start(EngineConfig::default().database_path(&path)).unwrap();
    engine
        .send(Command::ListThreads {
            request: RequestId(1),
            include_archived: false,
        })
        .unwrap();
    let listed = tokio::time::timeout(Duration::from_secs(2), events.recv())
        .await
        .unwrap();
    let Some(EngineEvent::ThreadList { threads, .. }) = listed else {
        panic!("expected the thread list: {listed:?}");
    };
    assert_eq!(threads.len(), 2);
    assert!(
        threads
            .iter()
            .any(|row| row.info.id == damaged && row.info.driver == DriverSpec::Unknown)
    );

    engine
        .send(Command::SendPrompt {
            thread: damaged.clone(),
            request: Some(RequestId(2)),
            text: "Remain local".into(),
        })
        .unwrap();
    let reply = tokio::time::timeout(Duration::from_secs(2), events.recv())
        .await
        .unwrap();
    assert!(matches!(
        reply,
        Some(EngineEvent::CommandRejected {
            request: Some(RequestId(2)),
            kind: RejectionKind::Other,
            ..
        })
    ));
    drop(engine);
    let store = Store::open(&path).unwrap();
    assert_eq!(store.read_after(&damaged, None).unwrap().len(), 1);
    assert_eq!(store.read_after(&healthy, None).unwrap().len(), 1);
    let db = rusqlite::Connection::open(&path).unwrap();
    let raw: String = db
        .query_row(
            "SELECT driver_json FROM threads WHERE id = 'damaged'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(raw, "{broken");
}

#[test]
fn a_failed_process_journal_move_leaves_saved_sessions_and_threads_available() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let journal = directory.path().join("threads.sqlite.processes");
    let aside = directory.path().join("threads.sqlite.processes.unreadable");
    std::fs::write(&journal, "malformed").unwrap();
    // A directory at the destination makes the move fail even when the
    // process can still open and write SQLite.
    std::fs::create_dir(&aside).unwrap();
    std::fs::write(aside.join("keep"), "").unwrap();
    let saved = ThreadId::new("saved");
    let fresh = ThreadId::new("fresh");
    {
        let mut store = Store::open(&path).unwrap();
        let mut with_session = record(&saved);
        with_session.harness_session_id = Some("previous".into());
        store.create_thread(&with_session).unwrap();
        store.create_thread(&record(&fresh)).unwrap();
    }
    let (engine, _) = crate::start(crate::EngineConfig::default().database_path(&path)).unwrap();
    drop(engine);
    let store = Store::open(&path).unwrap();
    let entries = store.read_after(&saved, None).unwrap();
    assert!(matches!(entries.as_slice(), [ThreadLogEntry {
        event: ThreadEvent::EngineNotice { text }, ..
    }] if text.contains("may still hold this harness session")));
    assert!(store.read_after(&fresh, None).unwrap().is_empty());
    assert_eq!(std::fs::read_to_string(journal).unwrap(), "malformed");
    assert!(aside.join("keep").exists());
}
