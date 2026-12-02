//! Exercises the public handle with a gated log and driver.

mod delegation_control;
mod gates;
mod permissions;
mod questions;
mod reply_delivery;
mod retirement;
mod stop_fact;
mod stop_progress;
mod stop_races;

use std::sync::atomic::{AtomicUsize, Ordering};

use avcode_events::{
    DriverSpec, EngineEvent, PermissionMode, RejectionKind, RequestId, Seq, StopReason,
    ThreadEvent, ThreadId, ThreadLogEntry,
};

use super::*;
use gates::{TestDriver, gate, within};

pub(super) type DriverFactory = Box<dyn Fn() -> Box<dyn DriverSession> + Send + Sync>;

fn make_engine_config() -> EngineConfig {
    let mut config = EngineConfig::default();
    let ids = AtomicUsize::new(0);
    config.drivers.test_driver = Some(Box::new(move || {
        Box::new(TestDriver::new(ids.fetch_add(1, Ordering::Relaxed)))
    }));
    config
}

fn create(engine: &Engine, request: u64, initial_prompt: Option<&str>) {
    engine
        .send(Command::StartThread {
            choice: Default::default(),
            request: RequestId(request),
            driver: DriverSpec::Scripted {
                script: "lifecycle-test".into(),
            },
            parent: None,
            working_directory: None,
            permission_mode: PermissionMode::Ask,
            initial_prompt: initial_prompt.map(str::to_owned),
        })
        .unwrap();
}

async fn started(events: &mut EngineEvents, request: u64) -> ThreadId {
    within(async {
        loop {
            if let EngineEvent::ThreadStarted {
                request: Some(id),
                thread,
            } = events.recv().await.unwrap()
                && id == RequestId(request)
            {
                return thread.id;
            }
        }
    })
    .await
}

fn prompt(engine: &Engine, thread: &ThreadId, text: &str, request: u64) {
    engine
        .send(Command::SendPrompt {
            thread: thread.clone(),
            request: Some(RequestId(request)),
            text: text.into(),
        })
        .unwrap();
}

fn stop(engine: &Engine, thread: &ThreadId, request: u64) {
    engine
        .send(Command::CancelTurn {
            thread: thread.clone(),
            request: Some(RequestId(request)),
        })
        .unwrap();
}

async fn through_end(events: &mut EngineEvents, thread: &ThreadId) -> Vec<ThreadLogEntry> {
    within(async {
        let mut entries = Vec::new();
        loop {
            if let EngineEvent::Thread { thread: id, entry } = events.recv().await.unwrap()
                && id == *thread
            {
                let ended = matches!(entry.event, ThreadEvent::TurnEnd { .. });
                entries.push(entry);
                if ended {
                    return entries;
                }
            }
        }
    })
    .await
}

async fn observe(events: &mut EngineEvents, event: impl Fn(&EngineEvent) -> bool) -> EngineEvent {
    within(async {
        loop {
            let next = events.recv().await.unwrap();
            if event(&next) {
                return next;
            }
        }
    })
    .await
}

#[tokio::test]
async fn stop_reaches_another_driver_while_the_writer_is_blocked() {
    let (blocked, gate) =
        gate(|event| matches!(event, ThreadEvent::MessageChunk { text } if text == "lock"));
    let (ready, mut driver_ready) = mpsc::unbounded_channel();
    let (cancelled, mut driver_cancelled) = mpsc::unbounded_channel();
    let mut config = EngineConfig::default().log_store(Arc::new(gate));
    config.drivers.test_driver = Some(Box::new(move || {
        Box::new(TestDriver::new(0).observed(ready.clone(), cancelled.clone()))
    }));
    let (engine, mut events) = start(config).unwrap();
    create(&engine, 1, None);
    let a = started(&mut events, 1).await;
    create(&engine, 2, None);
    let b = started(&mut events, 2).await;
    prompt(&engine, &b, "wait", 3);
    assert_eq!(within(driver_ready.recv()).await.as_deref(), Some("wait"));
    prompt(&engine, &a, "lock", 4);
    let blocked = blocked.entered().await;
    // The writer is still in A's append. B's driver must see the signal now.
    stop(&engine, &b, 5);
    assert_eq!(
        within(driver_cancelled.recv()).await.as_deref(),
        Some("wait")
    );
    drop(blocked);
    let entries = through_end(&mut events, &b).await;
    assert!(matches!(
        entries.last().unwrap().event,
        ThreadEvent::TurnEnd {
            reason: StopReason::Cancelled,
            ..
        }
    ));
}

#[tokio::test]
async fn a_cancelled_opening_is_durable_and_never_calls_the_driver() {
    for initial in [true, false] {
        let (blocked, gate) = gate(|event| matches!(event, ThreadEvent::UserMessage { .. }));
        let (engine, mut events) = start(make_engine_config().log_store(Arc::new(gate))).unwrap();
        let thread = if initial {
            create(&engine, 1, Some("initial"));
            None
        } else {
            create(&engine, 1, None);
            let thread = started(&mut events, 1).await;
            prompt(&engine, &thread, "initial", 2);
            Some(thread)
        };
        let blocked = blocked.entered().await;
        let opening_request = if let Some(thread) = &thread {
            stop(&engine, thread, 3);
            RequestId(2)
        } else {
            engine
                .send(Command::CancelStartThread {
                    start: RequestId(1),
                    request: RequestId(3),
                })
                .unwrap();
            RequestId(1)
        };
        drop(blocked);
        let thread = match thread {
            Some(thread) => thread,
            None => started(&mut events, 1).await,
        };
        let accepted = observe(&mut events, |event| {
            matches!(event, EngineEvent::PromptAccepted { .. })
        })
        .await;
        assert_eq!(
            accepted,
            EngineEvent::PromptAccepted {
                thread: thread.clone(),
                request: opening_request,
                seq: Seq(2)
            }
        );
        let entries = through_end(&mut events, &thread).await;
        assert!(matches!(
            &entries[..],
            [
                ThreadLogEntry {
                    event: ThreadEvent::TurnStopRequested,
                    ..
                },
                ThreadLogEntry {
                    event: ThreadEvent::TurnEnd {
                        reason: StopReason::Cancelled,
                        ..
                    },
                    ..
                }
            ]
        ));
    }
}

#[tokio::test]
async fn a_stop_during_final_save_reports_finishing_and_keeps_the_driver_outcome() {
    let (blocked, gate) =
        gate(|event| matches!(event, ThreadEvent::MessageChunk { text } if text == "0:final"));
    let (engine, mut events) = start(make_engine_config().log_store(Arc::new(gate))).unwrap();
    create(&engine, 1, None);
    let thread = started(&mut events, 1).await;
    prompt(&engine, &thread, "final", 2);
    let blocked = blocked.entered().await;
    stop(&engine, &thread, 3);
    observe(&mut events, |event| {
        matches!(
            event,
            EngineEvent::CommandRejected {
                request: Some(RequestId(3)),
                kind: RejectionKind::TurnFinishing,
                ..
            }
        )
    })
    .await;
    drop(blocked);
    let entries = through_end(&mut events, &thread).await;
    assert!(matches!(
        &entries[..],
        [
            ThreadLogEntry {
                event: ThreadEvent::MessageChunk { .. },
                ..
            },
            ThreadLogEntry {
                event: ThreadEvent::TurnEnd {
                    reason: StopReason::Completed,
                    ..
                },
                ..
            }
        ]
    ));
    stop(&engine, &thread, 4);
    observe(&mut events, |event| {
        matches!(
            event,
            EngineEvent::CommandRejected {
                request: Some(RequestId(4)),
                kind: RejectionKind::NoTurnRunning,
                ..
            }
        )
    })
    .await;
}

#[tokio::test]
async fn two_sends_before_the_first_save_open_one_turn() {
    let (blocked, gate) = gate(|event| matches!(event, ThreadEvent::UserMessage { .. }));
    let (engine, mut events) = start(make_engine_config().log_store(Arc::new(gate))).unwrap();
    create(&engine, 1, None);
    let thread = started(&mut events, 1).await;
    prompt(&engine, &thread, "fast", 2);
    let blocked = blocked.entered().await;
    prompt(&engine, &thread, "duplicate", 3);
    observe(&mut events, |event| {
        matches!(
            event,
            EngineEvent::CommandRejected {
                request: Some(RequestId(3)),
                kind: RejectionKind::TurnRunning,
                ..
            }
        )
    })
    .await;
    drop(blocked);
    let _ = through_end(&mut events, &thread).await;
    let log = replay(&engine, &mut events, &thread, None).await;
    let opened: Vec<_> = log
        .iter()
        .filter_map(|entry| match &entry.event {
            ThreadEvent::UserMessage { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(opened, ["fast"]);
}

#[tokio::test]
async fn a_forced_stop_crosses_the_deadline_and_reopens_with_a_fresh_session() {
    let (retired, mut retired_sessions) = mpsc::unbounded_channel();
    let mut config = make_engine_config().cancel_grace(Duration::ZERO);
    let ids = AtomicUsize::new(0);
    config.drivers.test_driver = Some(Box::new(move || {
        Box::new(TestDriver::new(ids.fetch_add(1, Ordering::Relaxed)).on_drop(retired.clone()))
    }));
    let (engine, mut events) = start(config).unwrap();
    create(&engine, 1, None);
    let thread = started(&mut events, 1).await;
    prompt(&engine, &thread, "ignore", 2);
    observe(&mut events, |event| matches!(event, EngineEvent::Thread { entry: ThreadLogEntry { event: ThreadEvent::MessageChunk { text }, .. }, .. } if text == "0:ignore")).await;
    let mut first = Vec::new();
    for request in 3..260 {
        stop(&engine, &thread, request);
        read_stop_reply(&mut events, &thread, RequestId(request), &mut first).await;
    }
    if !matches!(
        first.last().map(|entry| &entry.event),
        Some(ThreadEvent::TurnEnd { .. })
    ) {
        first.extend(through_end(&mut events, &thread).await);
    }
    assert_eq!(retired_sessions.try_recv(), Ok(0));
    // 257 stops of one turn write one fact.
    assert!(matches!(
        &first[..],
        [
            ThreadLogEntry {
                event: ThreadEvent::TurnStopRequested,
                ..
            },
            ThreadLogEntry {
                event: ThreadEvent::TurnEnd {
                    reason: StopReason::Cancelled,
                    detail: Some(_),
                    ..
                },
                ..
            }
        ]
    ));
    prompt(&engine, &thread, "next", 260);
    let second = through_end(&mut events, &thread).await;
    assert!(second.iter().any(
        |entry| matches!(&entry.event, ThreadEvent::MessageChunk { text } if text == "1:next")
    ));
    assert!(matches!(
        second.last().unwrap().event,
        ThreadEvent::TurnEnd {
            reason: StopReason::Completed,
            ..
        }
    ));
}

async fn read_stop_reply(
    events: &mut EngineEvents,
    thread: &ThreadId,
    request: RequestId,
    entries: &mut Vec<ThreadLogEntry>,
) {
    within(async {
        while let Some(event) = events.recv().await {
            if event.request_id() == Some(request) {
                return;
            }
            if let EngineEvent::Thread { thread: id, entry } = event
                && &id == thread
            {
                entries.push(entry);
            }
        }
        panic!("the event stream closed before a Stop reply");
    })
    .await;
}

#[tokio::test]
async fn shutdown_rejects_a_command_at_send_time() {
    let (mut engine, _events) = start(EngineConfig::default()).unwrap();
    engine.shutdown();
    assert_eq!(engine.send(Command::DiscoverHarnesses), Err(EngineStopped));
}

#[tokio::test]
async fn a_restart_skips_a_candidate_id_that_was_already_assigned() {
    for delete in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("threads.sqlite");
        let id = ThreadId::new("same-id");
        let config = || {
            let mut config = make_engine_config().database_path(&path);
            config.drivers.test_ids.push_back(id.clone());
            config
        };
        {
            let (engine, mut events) = start(config()).unwrap();
            create(&engine, 1, None);
            assert_eq!(started(&mut events, 1).await, id);
            if delete {
                engine
                    .send(Command::DeleteThread {
                        thread: id.clone(),
                        request: None,
                    })
                    .unwrap();
                observe(&mut events, |event| {
                    matches!(event, EngineEvent::ThreadDeleted { .. })
                })
                .await;
            }
        }
        let (engine, mut events) = start(config()).unwrap();
        create(&engine, 2, None);
        assert_ne!(started(&mut events, 2).await, id);
        if !delete {
            assert_eq!(
                replay(&engine, &mut events, &id, None).await[0].seq,
                Seq::FIRST
            );
        }
    }
}

#[tokio::test]
async fn a_backlogged_reader_recovers_every_entry_from_replay() {
    let (blocked, gate) =
        gate(|event| matches!(event, ThreadEvent::MessageChunk { text } if text == "0:burst"));
    let (engine, mut events) = start(make_engine_config().log_store(Arc::new(gate))).unwrap();
    create(&engine, 1, None);
    let thread = started(&mut events, 1).await;
    prompt(&engine, &thread, "burst", 2);
    // More than a queue worth of chunks reached the writer without an app read.
    let blocked = blocked.entered().await;
    let mut prefix = Vec::new();
    let mut lagged = false;
    let mut buffered = 0;
    while let Some(event) = events.try_recv() {
        buffered += 1;
        match event {
            EngineEvent::Thread { entry, .. } if !lagged => prefix.push(entry),
            EngineEvent::ThreadStreamLagged => {
                assert!(!lagged);
                lagged = true;
            }
            _ => {}
        }
    }
    assert!(lagged);
    assert!(buffered <= event_delivery::CAPACITY);
    drop(blocked);
    let _ = through_end(&mut events, &thread).await;
    prefix.extend(
        replay(
            &engine,
            &mut events,
            &thread,
            prefix.last().map(|entry| entry.seq),
        )
        .await,
    );
    assert_eq!(prefix, replay(&engine, &mut events, &thread, None).await);
    assert_eq!(prefix.len(), 4 + event_delivery::CAPACITY * 3);
}

async fn replay(
    engine: &Engine,
    events: &mut EngineEvents,
    thread: &ThreadId,
    after: Option<Seq>,
) -> Vec<ThreadLogEntry> {
    engine
        .send(Command::ReplayThread {
            thread: thread.clone(),
            after,
            page: None,
            request: None,
        })
        .unwrap();
    match observe(events, |event| {
        matches!(event, EngineEvent::ThreadReplay { .. })
    })
    .await
    {
        EngineEvent::ThreadReplay { entries, .. } => entries,
        _ => unreachable!(),
    }
}
