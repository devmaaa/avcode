//! The engine as the app sees it: commands in through [`Engine::send`], engine
//! events out through [`EngineEvents`], scripted threads in between.

// Helpers in a test file fail the test by panicking; that is their job.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

#[path = "handle/management.rs"]
mod management;
#[path = "handle/model_choice.rs"]
mod model_choice;
#[path = "handle/modes.rs"]
mod modes;
#[path = "handle/receipts.rs"]
mod receipts;
#[path = "handle/rejections.rs"]
mod rejections;

use std::collections::HashMap;
use std::time::Duration;

use avcode_engine::{EngineConfig, EngineEvents, MARKDOWN_TOUR, Script, start};
use avcode_events::{
    Command, DriverSpec, EngineEvent, PermissionMode, PermissionModeCause, PermissionOption,
    PermissionOptionId, PermissionOptionKind, PermissionOutcome, PermissionResolver, RejectionKind,
    RequestId, Seq, StopReason, ThreadEvent, ThreadId, ThreadLogEntry, ToolCall, ToolCallId,
    ToolCallUpdate, ToolKind, ToolStatus,
};

const PATIENCE: Duration = Duration::from_secs(10);
const TICK: Duration = Duration::from_millis(1);

async fn next(events: &mut EngineEvents) -> EngineEvent {
    tokio::time::timeout(PATIENCE, async {
        loop {
            let event = events.recv().await;
            if !matches!(event, Some(EngineEvent::ThreadSummaryChanged { .. })) {
                break event;
            }
        }
    })
    .await
    .expect("an engine event in time")
    .expect("the engine is running")
}

fn scripted(script: &str) -> DriverSpec {
    DriverSpec::Scripted {
        script: script.into(),
    }
}

async fn start_thread(
    engine: &avcode_engine::Engine,
    events: &mut EngineEvents,
    script: &str,
    request: u64,
) -> (ThreadId, ThreadLogEntry) {
    let _ = engine.send(Command::StartThread {
        choice: Default::default(),
        initial_prompt: None,
        request: RequestId(request),
        driver: scripted(script),
        parent: None,
        working_directory: None,
        permission_mode: PermissionMode::default(),
    });
    let id = match next(events).await {
        EngineEvent::ThreadStarted {
            request: Some(RequestId(answered)),
            thread,
        } if answered == request => thread.id,
        other => panic!("expected the thread to start, got {other:?}"),
    };
    let initial = assert_started_mode(events, &id, PermissionMode::Ask, PermissionMode::Ask).await;
    (id, initial)
}

async fn assert_started_mode(
    events: &mut EngineEvents,
    thread: &ThreadId,
    requested: PermissionMode,
    effective: PermissionMode,
) -> ThreadLogEntry {
    let EngineEvent::Thread { thread: of, entry } = next(events).await else {
        panic!("expected the first log entry");
    };
    assert_eq!(&of, thread);
    assert_eq!(entry.seq, Seq::FIRST);
    assert_eq!(
        entry.event,
        ThreadEvent::PermissionModeChanged {
            requested,
            effective,
            cause: PermissionModeCause::Person
        }
    );
    entry
}

/// Collects the live entries of `thread` until its turn ends.
async fn until_turn_end(events: &mut EngineEvents, thread: &ThreadId) -> Vec<ThreadLogEntry> {
    let mut entries = Vec::new();
    loop {
        if let EngineEvent::Thread { thread: of, entry } = next(events).await
            && &of == thread
        {
            let done = matches!(entry.event, ThreadEvent::TurnEnd { .. });
            entries.push(entry);
            if done {
                return entries;
            }
        }
    }
}

fn assert_gap_free(entries: &[ThreadLogEntry], first: u64) {
    let seqs: Vec<u64> = entries.iter().map(|entry| entry.seq.0).collect();
    let expected: Vec<u64> = (first..first + entries.len() as u64).collect();
    assert_eq!(seqs, expected, "sequence numbers run without a gap");
}

fn events_of(entries: &[ThreadLogEntry]) -> Vec<ThreadEvent> {
    entries.iter().map(|entry| entry.event.clone()).collect()
}

fn chunk(text: &str) -> ThreadEvent {
    ThreadEvent::MessageChunk { text: text.into() }
}

fn short_script() -> (Script, Vec<ThreadEvent>) {
    let tool = ToolCallId::new("t1");
    let played = vec![
        ThreadEvent::ThoughtChunk {
            text: "thinking".into(),
        },
        chunk("# Hel"),
        chunk("lo **wor"),
        ThreadEvent::ToolCall(ToolCall::new(tool.clone(), "Run tests", ToolKind::Execute)),
        ThreadEvent::ToolCallUpdate(
            ToolCallUpdate::new(tool.clone()).status(ToolStatus::InProgress),
        ),
        ThreadEvent::ToolCallUpdate(ToolCallUpdate::new(tool).status(ToolStatus::Completed)),
        chunk("ld**"),
    ];
    let script = played
        .iter()
        .cloned()
        .fold(Script::new(), |script, event| script.emit(TICK, event));
    (script, played)
}

#[tokio::test]
async fn a_prompt_yields_events_in_order_with_gap_free_sequence_numbers() {
    let (script, played) = short_script();
    let (engine, mut events) = start(EngineConfig::default().script("short", script)).unwrap();
    let (thread, _) = start_thread(&engine, &mut events, "short", 1).await;

    let _ = engine.send(Command::SendPrompt {
        request: None,
        thread: thread.clone(),
        text: "hi".into(),
    });
    let entries = until_turn_end(&mut events, &thread).await;

    assert_gap_free(&entries, 2);
    let mut expected = vec![ThreadEvent::UserMessage { text: "hi".into() }];
    expected.extend(played.iter().cloned());
    expected.push(ThreadEvent::TurnEnd {
        failure: None,
        stop_origin: None,
        reason: StopReason::Completed,
        detail: None,
    });
    assert_eq!(events_of(&entries), expected);

    // A second turn continues the numbering.
    let _ = engine.send(Command::SendPrompt {
        request: None,
        thread: thread.clone(),
        text: "again".into(),
    });
    let second = until_turn_end(&mut events, &thread).await;
    assert_gap_free(&second, entries.len() as u64 + 2);
}

#[tokio::test]
async fn replaying_the_log_gives_what_was_published_live() {
    let (script, _) = short_script();
    let (engine, mut events) = start(EngineConfig::default().script("short", script)).unwrap();
    let (thread, initial) = start_thread(&engine, &mut events, "short", 1).await;

    let mut live = vec![initial];
    for text in ["one", "two"] {
        let _ = engine.send(Command::SendPrompt {
            request: None,
            thread: thread.clone(),
            text: text.into(),
        });
        live.extend(until_turn_end(&mut events, &thread).await);
    }

    for after in [None, Some(Seq(3))] {
        let _ = engine.send(Command::ReplayThread {
            page: None,
            request: None,
            thread: thread.clone(),
            after,
        });
        let EngineEvent::ThreadReplay {
            thread: of,
            entries,
            ..
        } = next(&mut events).await
        else {
            panic!("expected a replay");
        };
        assert_eq!(of, thread);
        let skip = after.map_or(0, |seq| seq.0 as usize);
        assert_eq!(entries, live[skip..], "replay after {after:?}");
    }
}

#[tokio::test]
async fn cancelling_a_turn_ends_it() {
    let (engine, mut events) = start(EngineConfig::default()).unwrap();
    let (thread, _) = start_thread(&engine, &mut events, MARKDOWN_TOUR, 1).await;

    let _ = engine.send(Command::SendPrompt {
        request: None,
        thread: thread.clone(),
        text: "show me".into(),
    });
    // Let the answer start streaming, then cancel it.
    let mut entries = Vec::new();
    while !entries
        .iter()
        .any(|entry: &ThreadLogEntry| matches!(entry.event, ThreadEvent::MessageChunk { .. }))
    {
        if let EngineEvent::Thread { entry, .. } = next(&mut events).await {
            entries.push(entry);
        }
    }
    let _ = engine.send(Command::CancelTurn {
        request: None,
        thread: thread.clone(),
    });
    entries.extend(until_turn_end(&mut events, &thread).await);

    assert_gap_free(&entries, 2);
    assert_eq!(
        entries.last().map(|entry| &entry.event),
        Some(&ThreadEvent::TurnEnd {
            failure: None,
            stop_origin: None,
            reason: StopReason::Cancelled,
            detail: None,
        })
    );
    let streamed: String = entries
        .iter()
        .filter_map(|entry| match &entry.event {
            ThreadEvent::MessageChunk { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        !streamed.contains("That is the whole loop"),
        "the answer stopped part way"
    );

    // The thread is ready for the next turn, and a cancel with no turn
    // running is refused.
    let _ = engine.send(Command::CancelTurn {
        request: None,
        thread: thread.clone(),
    });
    assert!(matches!(
        next(&mut events).await,
        EngineEvent::CommandRejected {
            kind: RejectionKind::NoTurnRunning,
            ..
        }
    ));
}

#[tokio::test]
async fn two_threads_streaming_at_once_do_not_mix() {
    let words = |tag: &str| -> Vec<String> { (0..50).map(|n| format!("{tag}{n} ")).collect() };
    let script = |tag: &str| {
        words(tag).into_iter().fold(Script::new(), |script, word| {
            script.emit(TICK, chunk(&word))
        })
    };
    let config = EngineConfig::default()
        .script("alpha", script("a"))
        .script("beta", script("b"));
    let (engine, mut events) = start(config).unwrap();
    let (alpha, _) = start_thread(&engine, &mut events, "alpha", 1).await;
    let (beta, _) = start_thread(&engine, &mut events, "beta", 2).await;

    for thread in [&alpha, &beta] {
        let _ = engine.send(Command::SendPrompt {
            request: None,
            thread: thread.clone(),
            text: "go".into(),
        });
    }

    let mut by_thread: HashMap<ThreadId, Vec<ThreadLogEntry>> = HashMap::new();
    let mut ended = 0;
    let mut previous: Option<ThreadId> = None;
    let mut switches = 0;
    while ended < 2 {
        if let EngineEvent::Thread { thread, entry } = next(&mut events).await {
            if matches!(entry.event, ThreadEvent::TurnEnd { .. }) {
                ended += 1;
            }
            if previous
                .as_ref()
                .is_some_and(|previous| *previous != thread)
            {
                switches += 1;
            }
            previous = Some(thread.clone());
            by_thread.entry(thread).or_default().push(entry);
        }
    }

    for (thread, tag) in [(&alpha, "a"), (&beta, "b")] {
        let entries = &by_thread[thread];
        assert_gap_free(entries, 2);
        let streamed: Vec<String> = entries
            .iter()
            .filter_map(|entry| match &entry.event {
                ThreadEvent::MessageChunk { text } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            streamed,
            words(tag),
            "thread {thread} has only its own words, in order"
        );
    }
    assert!(switches > 1, "the two threads streamed at the same time");
}

#[tokio::test]
async fn a_permission_request_waits_for_its_answer() {
    let allow = PermissionOptionId::new("allow");
    let options = vec![
        PermissionOption {
            id: allow.clone(),
            label: "Allow".into(),
            kind: PermissionOptionKind::AllowOnce,
        },
        PermissionOption {
            id: PermissionOptionId::new("reject"),
            label: "Reject".into(),
            kind: PermissionOptionKind::RejectOnce,
        },
    ];
    let tool = ToolCallId::new("t1");
    let settle =
        |status| ThreadEvent::ToolCallUpdate(ToolCallUpdate::new(tool.clone()).status(status));
    let script = Script::new()
        .emit(
            TICK,
            ThreadEvent::ToolCall(ToolCall::new(tool.clone(), "Edit lib.rs", ToolKind::Edit)),
        )
        .ask_permission(TICK, tool.clone(), options)
        .emit(TICK, chunk("edited"));
    let (engine, mut events) = start(EngineConfig::default().script("ask", script)).unwrap();
    let (thread, _) = start_thread(&engine, &mut events, "ask", 1).await;

    // Answered: the script goes on.
    let _ = engine.send(Command::SendPrompt {
        request: None,
        thread: thread.clone(),
        text: "edit it".into(),
    });
    let id = loop {
        if let EngineEvent::Thread { entry, .. } = next(&mut events).await
            && let ThreadEvent::PermissionRequest { id, tool_call, .. } = entry.event
        {
            assert_eq!(tool_call, tool);
            break id;
        }
    };
    let _ = engine.answer_fixture_permission(Command::AnswerPermission {
        reviewed_through: None,
        request: None,
        thread: thread.clone(),
        id: id.clone(),
        outcome: PermissionOutcome::Selected {
            option: allow.clone(),
        },
    });
    let rest = until_turn_end(&mut events, &thread).await;
    assert_eq!(
        events_of(&rest),
        vec![
            ThreadEvent::PermissionResolved {
                id,
                outcome: PermissionOutcome::Selected { option: allow },
                by: PermissionResolver::Person,
            },
            chunk("edited"),
            settle(ToolStatus::Unresolved),
            ThreadEvent::TurnEnd {
                failure: None,
                stop_origin: None,
                reason: StopReason::Completed,
                detail: None,
            },
        ]
    );

    cancelled_while_waiting(&engine, &mut events, &thread).await;
}

/// Cancelled while waiting: the request is resolved before the turn ends.
async fn cancelled_while_waiting(
    engine: &avcode_engine::Engine,
    events: &mut EngineEvents,
    thread: &ThreadId,
) {
    let _ = engine.send(Command::SendPrompt {
        request: None,
        thread: thread.clone(),
        text: "edit it again".into(),
    });
    let id = loop {
        if let EngineEvent::Thread { entry, .. } = next(events).await
            && let ThreadEvent::PermissionRequest { id, .. } = entry.event
        {
            break id;
        }
    };
    let _ = engine.send(Command::CancelTurn {
        request: None,
        thread: thread.clone(),
    });
    let rest = until_turn_end(events, thread).await;
    assert_eq!(
        events_of(&rest),
        vec![
            ThreadEvent::TurnStopRequested,
            ThreadEvent::PermissionResolved {
                id,
                outcome: PermissionOutcome::Cancelled,
                by: PermissionResolver::Person,
            },
            ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(ToolCallId::new("t1")).status(ToolStatus::Stopped)
            ),
            ThreadEvent::TurnEnd {
                failure: None,
                stop_origin: None,
                reason: StopReason::Cancelled,
                detail: None,
            },
        ]
    );
}

#[tokio::test]
async fn commands_that_cannot_be_carried_out_are_rejected() {
    let (engine, mut events) = start(EngineConfig::default()).unwrap();

    let _ = engine.send(Command::StartThread {
        choice: Default::default(),
        initial_prompt: None,
        request: RequestId(9),
        driver: scripted("no such script"),
        parent: None,
        working_directory: None,
        permission_mode: PermissionMode::default(),
    });
    assert!(matches!(
        next(&mut events).await,
        EngineEvent::CommandRejected {
            request: Some(RequestId(9)),
            kind: RejectionKind::Other,
            ..
        }
    ));

    let _ = engine.send(Command::SendPrompt {
        request: None,
        thread: ThreadId::new("nobody"),
        text: "hello?".into(),
    });
    assert!(matches!(
        next(&mut events).await,
        EngineEvent::CommandRejected {
            thread: Some(_),
            kind: RejectionKind::ThreadNotFound,
            ..
        }
    ));

    let (thread, _) = start_thread(&engine, &mut events, MARKDOWN_TOUR, 1).await;
    let _ = engine.send(Command::SendPrompt {
        request: None,
        thread: thread.clone(),
        text: "first".into(),
    });
    let _ = engine.send(Command::SendPrompt {
        request: None,
        thread: thread.clone(),
        text: "second, too soon".into(),
    });
    loop {
        match next(&mut events).await {
            EngineEvent::CommandRejected {
                thread: of,
                kind: RejectionKind::TurnRunning,
                ..
            } => {
                assert_eq!(of, Some(thread));
                break;
            }
            EngineEvent::Thread { entry, .. } => {
                assert!(!matches!(entry.event, ThreadEvent::TurnEnd { .. }));
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[tokio::test]
async fn child_threads_name_their_parent() {
    let (engine, mut events) = start(EngineConfig::default()).unwrap();
    let (parent, _) = start_thread(&engine, &mut events, MARKDOWN_TOUR, 1).await;

    let _ = engine.send(Command::StartThread {
        choice: Default::default(),
        initial_prompt: None,
        request: RequestId(2),
        driver: scripted(MARKDOWN_TOUR),
        parent: Some(parent.clone()),
        working_directory: None,
        permission_mode: PermissionMode::default(),
    });
    let EngineEvent::ThreadStarted { thread, .. } = next(&mut events).await else {
        panic!("expected the child to start");
    };
    assert_eq!(thread.parent, Some(parent));
    assert_ne!(thread.id, thread.parent.clone().unwrap());
    assert_started_mode(
        &mut events,
        &thread.id,
        PermissionMode::Ask,
        PermissionMode::Ask,
    )
    .await;

    let _ = engine.send(Command::StartThread {
        choice: Default::default(),
        initial_prompt: None,
        request: RequestId(3),
        driver: scripted(MARKDOWN_TOUR),
        parent: Some(ThreadId::new("nobody")),
        working_directory: None,
        permission_mode: PermissionMode::default(),
    });
    assert!(matches!(
        next(&mut events).await,
        EngineEvent::CommandRejected {
            request: Some(RequestId(3)),
            kind: RejectionKind::ThreadNotFound,
            ..
        }
    ));
}

#[tokio::test]
async fn the_markdown_tour_plays_to_the_end() {
    let (engine, mut events) = start(EngineConfig::default().script_delay_factor(0.0)).unwrap();
    let (thread, _) = start_thread(&engine, &mut events, MARKDOWN_TOUR, 1).await;
    let _ = engine.send(Command::SendPrompt {
        request: None,
        thread: thread.clone(),
        text: "tour".into(),
    });
    let entries = until_turn_end(&mut events, &thread).await;
    assert_gap_free(&entries, 2);
    assert!(matches!(
        entries.last().map(|entry| &entry.event),
        Some(ThreadEvent::TurnEnd {
            reason: StopReason::Completed,
            ..
        })
    ));
}

#[tokio::test]
async fn batches_limit_redraw_work_and_keep_the_turn_in_order() {
    let (engine, mut events) = start(EngineConfig::default().script_delay_factor(0.0)).unwrap();
    let (thread, _) = start_thread(&engine, &mut events, MARKDOWN_TOUR, 1).await;
    let _ = engine.send(Command::SendPrompt {
        request: None,
        thread: thread.clone(),
        text: "tour".into(),
    });
    let mut entries = Vec::new();
    loop {
        let batch = tokio::time::timeout(PATIENCE, events.recv_batch())
            .await
            .expect("a batch in time")
            .expect("the engine is running");
        assert!(batch.len() <= 128);
        for event in batch {
            match event {
                EngineEvent::Thread { entry, .. } => entries.push(entry),
                EngineEvent::ThreadSummaryChanged { .. } => {}
                event => panic!("unexpected {event:?}"),
            }
        }
        if matches!(
            entries.last().map(|entry| &entry.event),
            Some(ThreadEvent::TurnEnd { .. })
        ) {
            break;
        }
    }
    assert!(entries.len() > 128);
    assert_gap_free(&entries, 2);
}

#[test]
fn events_can_be_awaited_without_a_tokio_runtime() {
    let (engine, mut events) = start(EngineConfig::default()).unwrap();
    let _ = engine.send(Command::StartThread {
        choice: Default::default(),
        initial_prompt: None,
        request: RequestId(1),
        driver: scripted(MARKDOWN_TOUR),
        parent: None,
        working_directory: None,
        permission_mode: PermissionMode::default(),
    });
    let batch = block_on(events.recv_batch()).expect("the engine is running");
    assert!(matches!(batch[0], EngineEvent::ThreadStarted { .. }));
}

/// A minimal executor with no Tokio in it, standing in for GPUI's.
fn block_on<F: Future>(future: F) -> F::Output {
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake, Waker};

    struct Unpark(std::thread::Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }

    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::park(),
        }
    }
}
