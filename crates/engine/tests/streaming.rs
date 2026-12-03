//! Measures the cost of waiting for a durable append during a burst.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::HashMap;
use std::time::{Duration, Instant};

use avcode_engine::{EngineConfig, EngineEvents, Script, start};
use avcode_events::{Command, DriverSpec, EngineEvent, PermissionMode, RequestId, ThreadEvent};

const THREADS: usize = 8;
const CHUNKS: usize = 256;

#[tokio::test]
#[ignore = "streaming measurement"]
#[allow(clippy::print_stdout)]
async fn acknowledged_append_streaming() {
    let directory = tempfile::tempdir().unwrap();
    let script = Script::new().stream_message(Duration::ZERO, &"chunk ".repeat(CHUNKS), &[6]);
    let config = || EngineConfig::default().script("burst", script.clone());
    let memory = burst(config()).await;
    let disk = burst(config().database_path(directory.path().join("threads.sqlite"))).await;
    println!("{THREADS} threads × {CHUNKS} six-byte chunks");
    for (name, result) in [("memory", memory), ("SQLite", disk)] {
        println!(
            "{name}: first chunk {:.3} ms, last chunk {:.3} ms, inter-chunk gap p50 {:.3} ms, p95 {:.3} ms, p99 {:.3} ms",
            millis(result.first),
            millis(result.last),
            millis(result.p50),
            millis(result.p95),
            millis(result.p99),
        );
    }
}

struct Burst {
    first: Duration,
    last: Duration,
    p50: Duration,
    p95: Duration,
    p99: Duration,
}

async fn burst(config: EngineConfig) -> Burst {
    let (engine, mut events) = start(config).unwrap();
    let mut threads = Vec::new();
    for id in 0..THREADS {
        let _ = engine.send(Command::StartThread {
            choice: Default::default(),
            initial_prompt: None,
            request: RequestId(id as u64),
            driver: DriverSpec::Scripted {
                script: "burst".into(),
            },
            parent: None,
            working_directory: None,
            permission_mode: PermissionMode::default(),
        });
        let EngineEvent::ThreadStarted { thread, .. } = next(&mut events).await else {
            panic!("expected a thread to start");
        };
        threads.push(thread.id);
    }
    let started = Instant::now();
    for thread in threads {
        let _ = engine.send(Command::SendPrompt {
            request: None,
            thread,
            text: "Start streaming".into(),
        });
    }
    let mut last_chunk = HashMap::new();
    let mut gaps = Vec::new();
    let mut first = None;
    let mut last = Duration::ZERO;
    let mut ended = 0;
    while ended < THREADS {
        let event = next(&mut events).await;
        let EngineEvent::Thread { thread, entry } = event else {
            panic!("expected a thread entry, got {event:?}");
        };
        match entry.event {
            ThreadEvent::MessageChunk { .. } => {
                last = started.elapsed();
                first.get_or_insert(last);
                if let Some(previous) = last_chunk.insert(thread, last) {
                    gaps.push(last - previous);
                }
            }
            ThreadEvent::TurnEnd { .. } => ended += 1,
            _ => {}
        }
    }
    assert_eq!(last_chunk.len(), THREADS);
    assert_eq!(gaps.len(), THREADS * (CHUNKS - 1));
    gaps.sort_unstable();
    Burst {
        first: first.unwrap(),
        last,
        p50: gaps[gaps.len() / 2],
        p95: gaps[gaps.len() * 95 / 100],
        p99: gaps[gaps.len() * 99 / 100],
    }
}

async fn next(events: &mut EngineEvents) -> EngineEvent {
    tokio::time::timeout(Duration::from_secs(30), async {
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

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}
