//! Checks scheduling, cancellation and quit during legacy thread preparation.

use avcode_events::{
    Command, EngineEvent, ModelChoice, ReplayPage, RequestId, Seq, ThreadLogEntry,
};
use avcode_storage::read_counts::CountSlices;
use std::time::{Duration, Instant};

use super::*;

const SLICE_PAUSE: Duration = Duration::from_millis(4);

#[tokio::test]
async fn sibling_replies_before_the_preparing_thread() {
    sibling_replies(12_000).await;
}

#[tokio::test]
#[ignore = "50,000-entry preparation concurrency probe"]
async fn sibling_replies_before_the_preparing_thread_long() {
    sibling_replies(50_000).await;
}

#[expect(clippy::print_stdout, reason = "prints command receipt times")]
async fn sibling_replies(len: usize) {
    let data = legacy_data(len);
    let path = data.path();
    let _pace = CountSlices::start_paced(&path, SLICE_PAUSE);
    let (long, other) = (Data::id(0), Data::id(1));
    let (mut engine, mut events) = crate::start(
        crate::EngineConfig::default()
            .database_path(&path)
            .script(SCRIPT, Default::default()),
    )
    .unwrap();
    let page = |thread: &ThreadId, request| Command::ReplayThread {
        thread: thread.clone(),
        after: None,
        page: Some(ReplayPage {
            before: None,
            limit: 50,
            forward: false,
        }),
        request: Some(RequestId(request)),
    };
    // Baseline: an idle engine answers a page at once.
    let started = Instant::now();
    engine.send(page(&other, 1)).unwrap();
    let baseline = wait(&mut events, RequestId(1), started).await;
    let started = Instant::now();
    engine
        .send(Command::SetModelChoice {
            thread: long.clone(),
            choice: ModelChoice::default(),
            request: Some(RequestId(2)),
        })
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    engine.send(page(&other, 3)).unwrap();
    engine.send(page(&long, 4)).unwrap();
    let mut seen = Vec::new();
    tokio::time::timeout(Duration::from_secs(600), async {
        while seen.len() < 3 {
            match events.recv().await.unwrap() {
                EngineEvent::ThreadReplayPage {
                    request: Some(request),
                    ..
                } if request.0 == 3 || request.0 == 4 => {
                    seen.push((request.0, started.elapsed()));
                }
                EngineEvent::ModelChoiceAccepted {
                    request: RequestId(2),
                    ..
                } => seen.push((2, started.elapsed())),
                EngineEvent::CommandRejected {
                    request: Some(request),
                    reason,
                    ..
                } => panic!("{request:?} rejected: {reason}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    engine.shutdown();
    println!(
        "{len} entries; idle page {baseline:?}; after a model choice on the unprepared thread:"
    );
    for &(request, at) in &seen {
        let what = match request {
            2 => "model choice accepted (long thread prepared)",
            3 => "page of ANOTHER thread answered",
            _ => "page of the long thread answered",
        };
        println!("  {at:?}: {what}");
    }
    let sibling = seen.iter().position(|(id, _)| *id == 3).unwrap();
    let accept = seen.iter().position(|(id, _)| *id == 2).unwrap();
    let own = seen.iter().position(|(id, _)| *id == 4).unwrap();
    assert!(
        sibling < accept && accept < own,
        "preparation reordered queued work"
    );
    assert!(seen[sibling].1 < Duration::from_millis(150));
}

async fn wait(events: &mut crate::EngineEvents, request: RequestId, started: Instant) -> Duration {
    loop {
        if let EngineEvent::ThreadReplayPage {
            request: Some(seen),
            ..
        } = events.recv().await.unwrap()
            && seen == request
        {
            return started.elapsed();
        }
    }
}

fn legacy_data(len: usize) -> Data {
    let data = Data::new().unwrap();
    let path = data.path();
    let mut store = Store::open(&path).unwrap();
    let long = Data::id(0);
    let other = Data::id(1);
    data.create(&mut store, &long).unwrap();
    data.create(&mut store, &other).unwrap();
    // Leave the long thread as a store upgraded from before control facts.
    Connection::open(&path)
        .unwrap()
        .execute(
            "UPDATE threads SET control_version = 0 WHERE id = ?1",
            [long.as_str()],
        )
        .unwrap();
    let mut entries = (1..=len).map(|n| ThreadLogEntry {
        seq: Seq(n as u64),
        time_ms: CLOCK + n as u64,
        event: if n == 1 {
            ThreadEvent::UserMessage { text: "go".into() }
        } else if n == len {
            ThreadEvent::TurnEnd {
                failure: None,
                stop_origin: None,
                reason: avcode_events::StopReason::Completed,
                detail: None,
            }
        } else {
            chunk(SEED, n, true)
        },
    });
    loop {
        let batch: Vec<_> = entries.by_ref().take(512).collect();
        if batch.is_empty() {
            break;
        }
        append(&mut store, &long, &batch).unwrap();
    }
    for n in 1..=10u64 {
        append(
            &mut store,
            &other,
            &[ThreadLogEntry {
                seq: Seq(n),
                time_ms: CLOCK + n,
                event: ThreadEvent::MessageChunk { text: "o".into() },
            }],
        )
        .unwrap();
    }
    data
}

#[tokio::test]
#[expect(clippy::print_stdout, reason = "reports Stop latency")]
async fn stop_and_refusal_overtake_preparation() {
    let len = 20_000;
    let data = legacy_data(len);
    let thread = Data::id(0);
    let timing = CountSlices::start_paced(&data.path(), SLICE_PAUSE);
    let (mut engine, mut events) = prepared_engine(&data, Default::default());
    engine.send(model(thread.clone(), 1)).unwrap();
    receive(&mut events, |event| matches!(event, EngineEvent::ThreadPreparation { threads } if threads.contains(&thread))).await;
    engine
        .send(Command::SendPrompt {
            thread: thread.clone(),
            text: "This must remain a draft.".into(),
            request: Some(RequestId(2)),
        })
        .unwrap();
    engine
        .send(Command::AnswerPermission {
            thread: thread.clone(),
            id: avcode_events::PermissionId::new("old"),
            outcome: avcode_events::PermissionOutcome::Cancelled,
            reviewed_through: None,
            request: Some(RequestId(3)),
        })
        .unwrap();
    let started = Instant::now();
    engine
        .send(Command::CancelTurn {
            thread: thread.clone(),
            request: Some(RequestId(4)),
        })
        .unwrap();

    let mut replies = Vec::new();
    let mut stop_elapsed = None;
    tokio::time::timeout(Duration::from_secs(30), async {
        while replies.len() < 5 {
            match events.recv().await.unwrap() {
                EngineEvent::CommandRejected {
                    request: Some(RequestId(3)),
                    kind: avcode_events::RejectionKind::PermissionNotWaiting,
                    ..
                } => replies.push(3),
                EngineEvent::CommandRejected {
                    request: Some(RequestId(2)),
                    kind: avcode_events::RejectionKind::PromptStopped,
                    ..
                } => replies.push(2),
                EngineEvent::TurnStopAccepted {
                    request: RequestId(4),
                    ..
                } => {
                    stop_elapsed = Some(started.elapsed());
                    replies.push(4);
                }
                EngineEvent::ThreadPreparation { threads } if threads.is_empty() => replies.push(0),
                EngineEvent::ModelChoiceAccepted {
                    request: RequestId(1),
                    ..
                } => replies.push(1),
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    let stop_elapsed = stop_elapsed.unwrap();
    let slice = timing.take().into_iter().max().unwrap();
    println!("Stop receipt in {stop_elapsed:?}, longest preparation slice {slice:?}");
    assert!(stop_elapsed <= slice + Duration::from_millis(25));
    assert_eq!(replies, [3, 4, 2, 0, 1]);
    engine.shutdown();
    assert!(
        Store::open(data.path())
            .unwrap()
            .read_after(&thread, Some(Seq(len as u64)))
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn subtree_stop_cancels_the_preparing_prompt() {
    let len = 20_000;
    let data = legacy_data(len);
    let _pace = CountSlices::start_paced(&data.path(), SLICE_PAUSE);
    let thread = Data::id(0);
    let (mut engine, mut events) = prepared_engine(&data, Default::default());
    engine
        .send(Command::SendPrompt {
            thread: thread.clone(),
            text: "This must remain a draft.".into(),
            request: Some(RequestId(1)),
        })
        .unwrap();
    receive(&mut events, |event| matches!(event, EngineEvent::ThreadPreparation { threads } if threads.contains(&thread))).await;
    engine
        .send(Command::StopSubtree {
            root: thread.clone(),
            request: Some(RequestId(2)),
        })
        .unwrap();
    receive(&mut events, |event| {
        matches!(
            event,
            EngineEvent::CommandRejected {
                request: Some(RequestId(1)),
                kind: avcode_events::RejectionKind::PromptStopped,
                ..
            }
        )
    })
    .await;
    receive(&mut events, |event| {
        matches!(
            event,
            EngineEvent::SubtreeStopAccepted {
                request: Some(RequestId(2)),
                ..
            }
        )
    })
    .await;
    engine.shutdown();
    let entries = Store::open(data.path())
        .unwrap()
        .read_after(&thread, Some(Seq(len as u64)))
        .unwrap();
    assert_eq!(entries.len(), 1);
    assert!(matches!(
        entries[0].event,
        ThreadEvent::SubtreeStopRequested
    ));
}

#[tokio::test]
#[expect(
    clippy::print_stdout,
    reason = "reports shutdown latency and the saved cursor"
)]
async fn quit_keeps_a_cursor_and_the_next_engine_resumes_it() {
    let len = 20_000;
    let data = legacy_data(len);
    let thread = Data::id(0);
    let timing = CountSlices::start_paced(&data.path(), SLICE_PAUSE);
    let (mut engine, mut events) = prepared_engine(&data, Default::default());
    engine.send(model(thread.clone(), 1)).unwrap();
    receive(&mut events, |event| matches!(event, EngineEvent::ThreadPreparation { threads } if threads.contains(&thread))).await;
    let started = Instant::now();
    engine.shutdown();
    let quit = started.elapsed();
    let slice = timing.take().into_iter().max().unwrap();
    assert!(quit <= slice + Duration::from_millis(25));
    assert!(data.path().with_file_name("threads.sqlite3-wal").exists());
    let (version, cursor): (i64, i64) = Connection::open(data.path())
        .unwrap()
        .query_row(
            "SELECT control_version, control_last_seq FROM threads WHERE id = ?1",
            [thread.as_str()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(version, -1);
    assert!((1..len as i64).contains(&cursor));
    let reads = avcode_storage::read_counts::CountReads::start(&data.path());
    let (mut reopened, mut events) = prepared_engine(&data, Default::default());
    reopened.send(model(thread, 2)).unwrap();
    receive(&mut events, |event| {
        matches!(
            event,
            EngineEvent::ModelChoiceAccepted {
                request: RequestId(2),
                ..
            }
        )
    })
    .await;
    let resumed = reads.take().rows;
    println!(
        "Quit in {quit:?}, longest preparation slice {slice:?}, cursor {cursor}, next open read {resumed} rows"
    );
    assert_eq!(resumed, len - cursor as usize);
    reopened.shutdown();
}

#[tokio::test]
async fn a_fast_preparation_does_not_show_a_notice() {
    let data = legacy_data(4);
    let (mut engine, mut events) = prepared_engine(&data, Default::default());
    engine.send(model(Data::id(0), 1)).unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match events.recv().await.unwrap() {
                EngineEvent::ThreadPreparation { .. } => {
                    panic!("brief preparation showed a notice")
                }
                EngineEvent::ModelChoiceAccepted {
                    request: RequestId(1),
                    ..
                } => break,
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    engine.shutdown();
}

fn model(thread: ThreadId, request: u64) -> Command {
    Command::SetModelChoice {
        thread,
        choice: ModelChoice::default(),
        request: Some(RequestId(request)),
    }
}

fn prepared_engine(data: &Data, script: crate::Script) -> (crate::Engine, crate::EngineEvents) {
    crate::start(
        crate::EngineConfig::default()
            .database_path(data.path())
            .script(SCRIPT, script),
    )
    .unwrap()
}

async fn receive(events: &mut crate::EngineEvents, mut matches: impl FnMut(EngineEvent) -> bool) {
    tokio::time::timeout(Duration::from_secs(30), async {
        while !matches(events.recv().await.unwrap()) {}
    })
    .await
    .unwrap();
}

mod deletion;
mod measurement;
