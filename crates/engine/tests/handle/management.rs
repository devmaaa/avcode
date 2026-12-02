use avcode_engine::Engine;
use avcode_events::{ThreadActivity, ThreadSummary};

use super::*;

#[path = "active_step.rs"]
mod active_step;
#[path = "rebind.rs"]
mod rebind;
#[path = "management_storage.rs"]
mod storage;

async fn receive(events: &mut EngineEvents) -> EngineEvent {
    tokio::time::timeout(PATIENCE, events.recv())
        .await
        .unwrap()
        .unwrap()
}

async fn changed(
    events: &mut EngineEvents,
    id: &ThreadId,
    accepts: impl Fn(&ThreadSummary) -> bool,
) -> ThreadSummary {
    loop {
        if let EngineEvent::ThreadSummaryChanged { summary } = receive(events).await
            && &summary.info.id == id
            && accepts(&summary)
        {
            return summary;
        }
    }
}

async fn list(
    engine: &Engine,
    events: &mut EngineEvents,
    include_archived: bool,
) -> Vec<ThreadSummary> {
    let _ = engine.send(Command::ListThreads {
        request: RequestId(100),
        include_archived,
    });
    loop {
        if let EngineEvent::ThreadList {
            request: RequestId(100),
            threads,
        } = receive(events).await
        {
            return threads;
        }
    }
}

async fn rejected(events: &mut EngineEvents, request: u64, expected: RejectionKind) {
    loop {
        if let EngineEvent::CommandRejected {
            request: answer,
            kind,
            ..
        } = receive(events).await
        {
            assert_eq!(answer, Some(RequestId(request)));
            assert_eq!(kind, expected);
            return;
        }
    }
}

fn start_command(
    request: u64,
    parent: Option<ThreadId>,
    script: &str,
    prompt: Option<&str>,
) -> Command {
    Command::StartThread {
        choice: Default::default(),
        request: RequestId(request),
        driver: scripted(script),
        parent,
        working_directory: None,
        permission_mode: PermissionMode::Ask,
        initial_prompt: prompt.map(str::to_owned),
    }
}

async fn started(events: &mut EngineEvents) -> ThreadId {
    loop {
        if let EngineEvent::ThreadStarted { thread, .. } = receive(events).await {
            return thread.id;
        }
    }
}

async fn replay(
    engine: &Engine,
    events: &mut EngineEvents,
    thread: &ThreadId,
) -> Vec<ThreadLogEntry> {
    let _ = engine.send(Command::ReplayThread {
        page: None,
        thread: thread.clone(),
        after: None,
        request: Some(RequestId(101)),
    });
    loop {
        if let EngineEvent::ThreadReplay {
            thread: id,
            entries,
        } = receive(events).await
        {
            assert_eq!(&id, thread);
            return entries;
        }
    }
}

#[tokio::test]
async fn an_archived_thread_rejects_new_prompts_through_the_engine() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("threads.sqlite");
    let config = || EngineConfig::default().database_path(&file);
    let (engine, mut events) = start(config()).unwrap();
    engine
        .send(start_command(1, None, "failed-turn", None))
        .unwrap();
    let thread = started(&mut events).await;
    engine
        .send(Command::SetThreadArchived {
            thread: thread.clone(),
            archived: true,
            request: None,
        })
        .unwrap();
    changed(&mut events, &thread, |row| row.archived).await;
    reject_archived_prompt(&engine, &mut events, &thread).await;
    drop(engine);

    let (engine, mut events) = start(config()).unwrap();
    reject_archived_prompt(&engine, &mut events, &thread).await;
    assert!(
        replay(&engine, &mut events, &thread)
            .await
            .iter()
            .all(|entry| !entry.event.opens_turn())
    );
}

async fn reject_archived_prompt(engine: &Engine, events: &mut EngineEvents, thread: &ThreadId) {
    engine
        .send(Command::SendPrompt {
            request: Some(RequestId(7)),
            thread: thread.clone(),
            text: "This should stay a draft.".into(),
        })
        .unwrap();
    loop {
        match receive(events).await {
            EngineEvent::CommandRejected {
                thread: from,
                request,
                kind,
                ..
            } => {
                assert_eq!(from.as_ref(), Some(thread));
                assert_eq!(request, Some(RequestId(7)));
                assert_eq!(kind, RejectionKind::ThreadArchived);
                break;
            }
            EngineEvent::PromptAccepted { .. } => panic!("the archived thread accepted a prompt"),
            _ => {}
        }
    }
}

#[tokio::test]
async fn an_initial_prompt_and_management_survive_replay_and_restart() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("threads.sqlite");
    let config = || {
        EngineConfig::default()
            .database_path(&file)
            .script_delay_factor(0.0)
    };
    let (engine, mut events) = start(config()).unwrap();
    let text = "## [Find](https://example.org) the **problem**";
    let _ = engine.send(start_command(1, None, "failed-turn", Some(text)));
    let thread = started(&mut events).await;
    let running = changed(&mut events, &thread, |row| {
        row.activity == ThreadActivity::Running
    })
    .await;
    assert_eq!(running.title, "Find the problem");
    assert_eq!(running.turn_started_at_ms, Some(running.created_at_ms));
    assert!(!running.unread);
    let failed = changed(&mut events, &thread, |row| {
        row.activity == ThreadActivity::Failed
    })
    .await;
    assert!(failed.turn_started_at_ms.is_none());
    assert!(failed.unread);
    assert!(failed.updated_at_ms >= running.updated_at_ms);
    let log = replay(&engine, &mut events, &thread).await;
    assert_initial_log(&log, text, failed.last_attention_seq);

    let saved = configure_summary(&engine, &mut events, &thread).await;
    assert_eq!(saved.title, "My name");
    assert!(saved.title_is_manual && saved.pinned && saved.unread);
    assert!(list(&engine, &mut events, false).await.is_empty());
    drop(engine);

    let (engine, mut events) = start(config()).unwrap();
    assert_eq!(list(&engine, &mut events, true).await, [saved]);
    assert_eq!(
        &replay(&engine, &mut events, &thread).await[..log.len()],
        log
    );
    restore_summary(&engine, &mut events, &thread).await;
}

fn assert_initial_log(log: &[ThreadLogEntry], text: &str, attention: Option<Seq>) {
    assert_eq!(log.len(), 4);
    assert!(matches!(
        log[0].event,
        ThreadEvent::PermissionModeChanged {
            effective: PermissionMode::Ask,
            ..
        }
    ));
    assert_eq!(log[1].event, ThreadEvent::UserMessage { text: text.into() });
    assert_eq!(attention, log.last().map(|entry| entry.seq));
}

async fn configure_summary(
    engine: &Engine,
    events: &mut EngineEvents,
    thread: &ThreadId,
) -> ThreadSummary {
    let _ = engine.send(Command::RenameThread {
        thread: thread.clone(),
        title: " My name ".into(),
        request: None,
    });
    let _ = engine.send(Command::SetThreadPinned {
        thread: thread.clone(),
        pinned: true,
        request: None,
    });
    let _ = engine.send(Command::SetPermissionMode {
        thread: thread.clone(),
        mode: PermissionMode::ReadOnly,
        request: None,
    });
    changed(events, thread, |row| {
        row.permission_mode == PermissionMode::ReadOnly
    })
    .await;
    let _ = engine.send(Command::SetThreadArchived {
        thread: thread.clone(),
        archived: true,
        request: None,
    });
    changed(events, thread, |row| row.archived).await
}

async fn restore_summary(engine: &Engine, events: &mut EngineEvents, thread: &ThreadId) {
    let _ = engine.send(Command::SetThreadArchived {
        thread: thread.clone(),
        archived: false,
        request: None,
    });
    let _ = engine.send(Command::SetThreadPinned {
        thread: thread.clone(),
        pinned: false,
        request: None,
    });
    let _ = engine.send(Command::SendPrompt {
        thread: thread.clone(),
        text: "New message".into(),
        request: None,
    });
    changed(events, thread, |row| {
        row.activity == ThreadActivity::Running
    })
    .await;
    let failed = changed(events, thread, |row| row.activity == ThreadActivity::Failed).await;
    assert_eq!(failed.title, "My name");
    assert!(!failed.pinned && !failed.archived);
    let _ = engine.send(Command::RenameThread {
        thread: thread.clone(),
        title: String::new(),
        request: None,
    });
    let restored = changed(events, thread, |row| !row.title_is_manual).await;
    assert_eq!(restored.title, "Find the problem");
}

fn allow_option() -> PermissionOption {
    PermissionOption {
        id: PermissionOptionId::new("allow"),
        kind: PermissionOptionKind::AllowOnce,
        label: "Allow".into(),
    }
}

fn waiting_script() -> Script {
    let one = ToolCallId::new("one");
    let two = ToolCallId::new("two");
    Script::new()
        .emit(
            Duration::ZERO,
            ThreadEvent::ToolCall(ToolCall::new(one.clone(), "First tool", ToolKind::Read)),
        )
        .emit(
            Duration::ZERO,
            ThreadEvent::ToolCall(ToolCall::new(two.clone(), "Second tool", ToolKind::Execute)),
        )
        .ask_permissions(
            Duration::ZERO,
            vec![(one, vec![allow_option()]), (two, vec![allow_option()])],
        )
}

#[tokio::test]
async fn two_permissions_wait_and_an_old_read_cannot_clear_later_attention() {
    let directory = tempfile::tempdir().unwrap();
    let (engine, mut events) = start(
        EngineConfig::default()
            .database_path(directory.path().join("threads.sqlite"))
            .script("waiting", waiting_script()),
    )
    .unwrap();
    let _ = engine.send(start_command(1, None, "waiting", Some("Start")));
    let thread = started(&mut events).await;
    let first = changed(&mut events, &thread, |row| {
        row.pending_permissions.len() == 1
    })
    .await;
    let both = changed(&mut events, &thread, |row| {
        row.pending_permissions.len() == 2
    })
    .await;
    assert_eq!(both.activity, ThreadActivity::WaitingForPermission);
    assert!(both.unread && both.turn_started_at_ms.is_some());
    assert_eq!(both.pending_permissions[0].title, "First tool");
    assert_eq!(both.pending_permissions[1].title, "Second tool");
    assert_eq!(
        list(&engine, &mut events, false).await.as_slice(),
        std::slice::from_ref(&both)
    );
    let _ = engine.send(Command::MarkThreadRead {
        thread: thread.clone(),
        through: first.last_attention_seq.unwrap(),
        request: None,
    });
    assert!(list(&engine, &mut events, false).await[0].unread);

    let answer = |index: usize, request| {
        let pending = &both.pending_permissions[index];
        let _ = engine.send(Command::AnswerPermission {
            reviewed_through: None,
            thread: thread.clone(),
            id: pending.id.clone(),
            outcome: PermissionOutcome::Selected {
                option: pending.options[0].id.clone(),
            },
            request: Some(RequestId(request)),
        });
    };
    answer(0, 10);
    let only_second = changed(&mut events, &thread, |row| {
        row.pending_permissions.len() == 1
    })
    .await;
    assert_eq!(
        only_second.pending_permissions,
        both.pending_permissions[1..]
    );
    answer(0, 11);
    rejected(&mut events, 11, RejectionKind::PermissionNotWaiting).await;
    answer(1, 12);
    let running = changed(&mut events, &thread, |row| {
        row.activity == ThreadActivity::Running
    })
    .await;
    assert!(running.pending_permissions.is_empty());
    let done = changed(&mut events, &thread, |row| {
        row.activity == ThreadActivity::Idle
    })
    .await;
    let _ = engine.send(Command::MarkThreadRead {
        thread: thread.clone(),
        through: both.last_attention_seq.unwrap(),
        request: None,
    });
    assert!(list(&engine, &mut events, false).await[0].unread);
    let _ = engine.send(Command::MarkThreadRead {
        thread: thread.clone(),
        through: done.last_attention_seq.unwrap(),
        request: None,
    });
    assert!(
        !changed(&mut events, &thread, |row| !row.unread)
            .await
            .unread
    );
    let _ = engine.send(Command::MarkThreadUnread {
        thread: thread.clone(),
        request: None,
    });
    assert!(changed(&mut events, &thread, |row| row.unread).await.unread);
    let log = replay(&engine, &mut events, &thread).await;
    assert_eq!(log.last().map(|entry| entry.seq), done.last_attention_seq);
    for permission in both.pending_permissions {
        assert!(matches!(&log[(permission.seq.0 - 1) as usize].event,
            ThreadEvent::PermissionRequest { id, tool_call, .. } if *id == permission.id && *tool_call == permission.tool_call));
    }
}

#[tokio::test]
async fn archive_and_delete_follow_the_tree_even_with_a_waiting_descendant() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("threads.sqlite");
    let config = || {
        EngineConfig::default()
            .database_path(&file)
            .script("waiting", waiting_script())
    };
    let (engine, mut events) = start(config()).unwrap();
    let _ = engine.send(start_command(1, None, "waiting", None));
    let root = started(&mut events).await;
    let _ = engine.send(start_command(2, Some(root.clone()), "waiting", None));
    let child = started(&mut events).await;
    let _ = engine.send(start_command(
        3,
        Some(child.clone()),
        "waiting",
        Some("Start"),
    ));
    let grandchild = started(&mut events).await;
    changed(&mut events, &grandchild, |row| {
        row.pending_permissions.len() == 2
    })
    .await;
    let _ = engine.send(Command::DeleteThread {
        thread: root.clone(),
        request: Some(RequestId(4)),
    });
    rejected(&mut events, 4, RejectionKind::SubtreeTurnRunning).await;
    let _ = engine.send(Command::SetThreadArchived {
        thread: root.clone(),
        archived: true,
        request: None,
    });
    assert!(list(&engine, &mut events, false).await.is_empty());
    let archived = list(&engine, &mut events, true).await;
    assert_eq!(archived.len(), 3);
    assert!(archived.iter().all(|row| row.archived));
    let waiting = archived
        .iter()
        .find(|row| row.info.id == grandchild)
        .unwrap();
    assert_eq!(waiting.pending_permissions.len(), 2);
    assert_eq!(waiting.activity, ThreadActivity::WaitingForPermission);
    let _ = engine.send(start_command(5, Some(child.clone()), "waiting", None));
    rejected(&mut events, 5, RejectionKind::ThreadArchived).await;
    let _ = engine.send(Command::SetThreadArchived {
        thread: child.clone(),
        archived: false,
        request: Some(RequestId(6)),
    });
    rejected(&mut events, 6, RejectionKind::ThreadArchived).await;
    let _ = engine.send(Command::CancelTurn {
        thread: grandchild.clone(),
        request: None,
    });
    changed(&mut events, &grandchild, |row| {
        row.activity == ThreadActivity::Idle
    })
    .await;
    let _ = engine.send(Command::DeleteThread {
        thread: root.clone(),
        request: None,
    });
    let mut deleted = Vec::new();
    while deleted.len() < 3 {
        if let EngineEvent::ThreadDeleted { thread } = receive(&mut events).await {
            deleted.push(thread);
        }
    }
    deleted.sort_unstable();
    let mut expected = [root, child.clone(), grandchild.clone()];
    expected.sort_unstable();
    assert_eq!(deleted, expected);
    let _ = engine.send(start_command(7, Some(child), "waiting", None));
    rejected(&mut events, 7, RejectionKind::ThreadNotFound).await;
    let _ = engine.send(Command::ReplayThread {
        page: None,
        thread: grandchild,
        after: None,
        request: Some(RequestId(8)),
    });
    rejected(&mut events, 8, RejectionKind::ThreadNotFound).await;
    drop(engine);
    let (engine, mut events) = start(config()).unwrap();
    assert!(list(&engine, &mut events, true).await.is_empty());
    let db = rusqlite::Connection::open(&file).unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM thread_log", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn ten_thousand_chunks_publish_only_turn_boundary_summaries() {
    let directory = tempfile::tempdir().unwrap();
    let half = "x".repeat(5_000);
    let script = Script::new()
        .stream_message(Duration::ZERO, &half, &[1])
        .flush_output()
        .stream_message(Duration::ZERO, &half, &[1]);
    let (engine, mut events) = start(
        EngineConfig::default()
            .database_path(directory.path().join("threads.sqlite"))
            .script("burst", script),
    )
    .unwrap();
    let _ = engine.send(start_command(1, None, "burst", Some("Start")));
    let thread = started(&mut events).await;
    let mut chunks = 0;
    let mut lagged = false;
    let mut activities = Vec::new();
    loop {
        match receive(&mut events).await {
            EngineEvent::Thread { entry, .. }
                if matches!(entry.event, ThreadEvent::MessageChunk { .. }) =>
            {
                chunks += 1;
            }
            EngineEvent::ThreadSummaryChanged { summary } => {
                assert_eq!(summary.info.id, thread);
                activities.push(summary.activity);
                if summary.activity == ThreadActivity::Idle {
                    break;
                }
            }
            EngineEvent::ThreadStreamLagged => lagged = true,
            _ => {}
        }
    }
    if !lagged {
        assert_eq!(chunks, 10_000);
    }
    let log = replay(&engine, &mut events, &thread).await;
    assert_eq!(
        log.iter()
            .filter(|entry| matches!(entry.event, ThreadEvent::MessageChunk { .. }))
            .count(),
        10_000
    );
    assert_eq!(activities, [ThreadActivity::Running, ThreadActivity::Idle]);
}

#[tokio::test]
async fn every_thread_command_echoes_a_request_when_the_thread_is_absent() {
    let (engine, mut events) = start(EngineConfig::default()).unwrap();
    let thread = ThreadId::new("absent");
    let request = Some(RequestId(7));
    for command in [
        Command::SendPrompt {
            thread: thread.clone(),
            text: "Test".into(),
            request,
        },
        Command::CancelTurn {
            thread: thread.clone(),
            request,
        },
        Command::AnswerPermission {
            reviewed_through: None,
            thread: thread.clone(),
            id: avcode_events::PermissionId::new("missing"),
            outcome: PermissionOutcome::Cancelled,
            request,
        },
        Command::ReplayThread {
            page: None,
            thread: thread.clone(),
            after: None,
            request,
        },
        Command::SetPermissionMode {
            thread: thread.clone(),
            mode: PermissionMode::ReadOnly,
            request,
        },
        Command::RenameThread {
            thread: thread.clone(),
            title: "Name".into(),
            request,
        },
        Command::SetThreadPinned {
            thread: thread.clone(),
            pinned: true,
            request,
        },
        Command::SetThreadArchived {
            thread: thread.clone(),
            archived: true,
            request,
        },
        Command::MarkThreadRead {
            thread: thread.clone(),
            through: Seq(0),
            request,
        },
        Command::MarkThreadUnread {
            thread: thread.clone(),
            request,
        },
        Command::DeleteThread { thread, request },
    ] {
        let _ = engine.send(command);
        rejected(&mut events, 7, RejectionKind::ThreadNotFound).await;
    }
}

#[tokio::test]
async fn a_reported_model_and_the_read_position_survive_restart() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("threads.sqlite");
    let config = || {
        let script = Script::new().emit(
            Duration::ZERO,
            ThreadEvent::ThreadModelReported {
                model: "example-model".into(),
            },
        );
        EngineConfig::default()
            .database_path(&file)
            .script("model", script)
    };
    let (engine, mut events) = start(config()).unwrap();
    let _ = engine.send(start_command(1, None, "model", Some("Show the model")));
    let thread = started(&mut events).await;
    let reported = changed(&mut events, &thread, |row| row.model.is_some()).await;
    assert_eq!(reported.activity, ThreadActivity::Running);
    assert_eq!(reported.model.as_deref(), Some("example-model"));
    let completed = changed(&mut events, &thread, |row| {
        row.activity == ThreadActivity::Idle
    })
    .await;
    let _ = engine.send(Command::MarkThreadRead {
        thread: thread.clone(),
        through: completed.last_attention_seq.unwrap(),
        request: None,
    });
    let read = changed(&mut events, &thread, |row| !row.unread).await;
    drop(engine);

    let (engine, mut events) = start(config()).unwrap();
    assert_eq!(list(&engine, &mut events, false).await, [read]);
    assert!(
        replay(&engine, &mut events, &thread)
            .await
            .iter()
            .any(|entry| matches!(&entry.event,
        ThreadEvent::ThreadModelReported { model } if model == "example-model"))
    );
}
