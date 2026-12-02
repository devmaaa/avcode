//! Measures other threads' operations while a long legacy log prepares.

use avcode_events::{
    PermissionId, PermissionOption, PermissionOptionId, PermissionOptionKind, PermissionOutcome,
    ToolCallId,
};
use avcode_storage::read_counts::CountSlices;

use super::*;

const SAMPLES: u64 = 48;

#[tokio::test]
#[ignore = "250,000-entry latency and slice measurements"]
#[expect(clippy::print_stdout, reason = "reports the measured latency gates")]
async fn preparation_latency() {
    let len = 250_000;
    let data = legacy_data(len);
    let path = data.path();
    let baseline_data = Data::new().unwrap();
    let interrupt_data = Data::new().unwrap();
    fs::copy(&path, baseline_data.path()).unwrap();
    fs::copy(&path, interrupt_data.path()).unwrap();
    let mut baseline = Store::open(baseline_data.path()).unwrap();
    let start = Instant::now();
    baseline.prepare_control(&Data::id(0)).unwrap();
    let sequential = start.elapsed();
    drop(baseline);

    let (mut engine, mut events) = prepared_engine(&data, permission_script());
    let idle = samples(&engine, &mut events).await;
    let timing = CountSlices::start(&path);
    let started = Instant::now();
    engine.send(model(Data::id(0), 901)).unwrap();
    receive(
        &mut events,
        |event| matches!(event, EngineEvent::ThreadPreparation { threads } if !threads.is_empty()),
    )
    .await;
    let busy = samples(&engine, &mut events).await;
    receive(&mut events, |event| {
        matches!(
            event,
            EngineEvent::ModelChoiceAccepted {
                request: RequestId(901),
                ..
            }
        )
    })
    .await;
    let elapsed = started.elapsed();
    engine.shutdown();
    assert_ready_reads(&data).await;

    let mut slices = timing.take();
    let count = slices.len();
    let slice_p95 = percentile(&mut slices);
    println!(
        "preparation {sequential:?} -> {elapsed:?}; {count} slices, p95 {slice_p95:?}, max {:?}",
        slices.last().unwrap()
    );
    for (label, (idle, busy)) in ["page", "append", "answer"]
        .into_iter()
        .zip(idle.into_iter().zip(busy))
    {
        println!(
            "{label} p95 {idle:?} -> {busy:?}, {:.2}x",
            busy.as_secs_f64() / idle.as_secs_f64()
        );
    }
    assert_long_stop_and_quit(&interrupt_data, len).await;
    assert!(
        elapsed <= sequential.mul_f64(1.25),
        "preparation was more than 25% slower"
    );
    assert!(
        idle.into_iter()
            .zip(busy)
            .all(|(idle, busy)| busy <= idle * 2),
        "a sibling operation doubled its p95"
    );
}

#[expect(
    clippy::print_stdout,
    reason = "reports Stop, quit and resume on the long fixture"
)]
async fn assert_long_stop_and_quit(data: &Data, len: usize) {
    let path = data.path();
    let thread = Data::id(0);
    let (mut engine, mut events) = prepared_engine(data, Default::default());
    let slices = CountSlices::start(&path);
    engine
        .send(Command::SendPrompt {
            thread: thread.clone(),
            text: "Keep this draft unsent.".into(),
            request: Some(RequestId(1)),
        })
        .unwrap();
    wait_for_notice(&mut events).await;
    let started = Instant::now();
    engine
        .send(Command::CancelTurn {
            thread: thread.clone(),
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
    let stop = started.elapsed();
    let stop_slice = slices.take().into_iter().max().unwrap();
    assert!(
        stop <= stop_slice + Duration::from_millis(25),
        "Stop took {stop:?} with a longest slice of {stop_slice:?}"
    );
    assert_eq!(
        Store::open_read_only(&path)
            .unwrap()
            .last_seq(&thread)
            .unwrap(),
        Some(Seq(len as u64))
    );

    engine.send(model(thread.clone(), 3)).unwrap();
    wait_for_notice(&mut events).await;
    let started = Instant::now();
    engine.shutdown();
    let quit = started.elapsed();
    let quit_slice = slices.take().into_iter().max().unwrap();
    assert!(
        quit <= quit_slice + Duration::from_millis(25),
        "quit took {quit:?} with a longest slice of {quit_slice:?}"
    );
    let first = saved_cursor(&path, &thread, len);
    let reads = avcode_storage::read_counts::CountReads::start(&path);
    let (mut reopened, mut events) = prepared_engine(data, Default::default());
    reopened.send(model(thread.clone(), 4)).unwrap();
    wait_for_notice(&mut events).await;
    reopened.shutdown();
    let second = saved_cursor(&path, &thread, len);
    assert!(second > first);
    assert_eq!(reads.take().rows, second - first);
    println!(
        "long Stop {stop:?} (slice max {stop_slice:?}); quit {quit:?} (slice max {quit_slice:?}); reopen advanced cursor {first} -> {second}"
    );
}

async fn wait_for_notice(events: &mut crate::EngineEvents) {
    receive(
        events,
        |event| matches!(event, EngineEvent::ThreadPreparation { threads } if !threads.is_empty()),
    )
    .await;
}

fn saved_cursor(path: &Path, thread: &ThreadId, len: usize) -> usize {
    let (version, cursor): (i64, i64) = Connection::open(path)
        .unwrap()
        .query_row(
            "SELECT control_version, control_last_seq FROM threads WHERE id = ?1",
            [thread.as_str()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(version, -1);
    let cursor = cursor as usize;
    assert!((1..len).contains(&cursor));
    cursor
}

async fn assert_ready_reads(data: &Data) {
    let counter = avcode_storage::read_counts::CountReads::start(&data.path());
    let (mut engine, mut events) = prepared_engine(data, Default::default());
    assert_eq!(counter.take().rows, 0, "ready restart");
    engine.send(model(Data::id(0), 902)).unwrap();
    receive(&mut events, |event| {
        matches!(
            event,
            EngineEvent::ModelChoiceAccepted {
                request: RequestId(902),
                ..
            }
        )
    })
    .await;
    assert_eq!(counter.take().rows, 0, "ready task reopen");
    engine.shutdown();
}

fn permission_script() -> crate::Script {
    crate::Script::new().ask_permission(
        Duration::ZERO,
        ToolCallId::new("scripted-check"),
        vec![PermissionOption {
            id: PermissionOptionId::new("refuse"),
            label: "Refuse".into(),
            kind: PermissionOptionKind::RejectOnce,
        }],
    )
}

async fn samples(engine: &crate::Engine, events: &mut crate::EngineEvents) -> [Duration; 3] {
    let mut pages = Vec::new();
    let mut appends = Vec::new();
    let mut answers = Vec::new();
    for sample in 0..=SAMPLES {
        let sibling = Data::id(1);
        let started = Instant::now();
        engine
            .send(Command::ReplayThread {
                thread: sibling.clone(),
                after: None,
                request: Some(RequestId(9010 + sample)),
                page: Some(ReplayPage {
                    before: None,
                    forward: false,
                    limit: 8,
                }),
            })
            .unwrap();
        let page = wait(events, RequestId(9010 + sample), started).await;
        let (append, answer) = permission_turn(engine, events, sibling, sample).await;
        if sample != 0 {
            pages.push(page);
            appends.push(append);
            answers.push(answer);
        }
    }
    [
        percentile(&mut pages),
        percentile(&mut appends),
        percentile(&mut answers),
    ]
}

async fn permission_turn(
    engine: &crate::Engine,
    events: &mut crate::EngineEvents,
    thread: ThreadId,
    sample: u64,
) -> (Duration, Duration) {
    let request = RequestId(9200 + sample);
    let started = Instant::now();
    engine
        .send(Command::SendPrompt {
            thread: thread.clone(),
            text: "A scripted tool will ask.".into(),
            request: Some(request),
        })
        .unwrap();
    receive(events, |event| matches!(event, EngineEvent::PromptAccepted { request: actual, .. } if actual == request)).await;
    let append = started.elapsed();
    let permission = waiting_permission(events, &thread).await;
    let started = Instant::now();
    engine
        .send(Command::AnswerPermission {
            thread: thread.clone(),
            id: permission.clone(),
            reviewed_through: None,
            outcome: PermissionOutcome::Selected {
                option: PermissionOptionId::new("refuse"),
            },
            request: Some(RequestId(9400 + sample)),
        })
        .unwrap();
    receive(events, |event| matches!(event, EngineEvent::Thread { thread: actual, entry }
        if actual == thread && matches!(&entry.event, ThreadEvent::PermissionResolved { id, .. } if id == &permission))).await;
    let answer = started.elapsed();
    receive(events, |event| {
        matches!(event, EngineEvent::Thread { thread: actual, entry }
        if actual == thread && matches!(entry.event, ThreadEvent::TurnEnd { .. }))
    })
    .await;
    (append, answer)
}

async fn waiting_permission(events: &mut crate::EngineEvents, thread: &ThreadId) -> PermissionId {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let EngineEvent::Thread {
                thread: actual,
                entry,
            } = events.recv().await.unwrap()
                && &actual == thread
                && let ThreadEvent::PermissionRequest { id, .. } = entry.event
            {
                return id;
            }
        }
    })
    .await
    .unwrap()
}

fn percentile(times: &mut [Duration]) -> Duration {
    times.sort_unstable();
    times[(times.len() - 1) * 95 / 100]
}
