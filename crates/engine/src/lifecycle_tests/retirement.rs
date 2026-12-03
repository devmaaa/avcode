//! Prompts routed around a forced stop's durable turn boundary.

use super::*;

#[tokio::test]
async fn prompts_routed_on_either_side_of_commit_reach_a_fresh_session() {
    for after_commit in [false, true] {
        let (engine, mut events) =
            start(make_engine_config().cancel_grace(Duration::ZERO)).unwrap();
        create(&engine, 1, None);
        let thread = started(&mut events, 1).await;
        prompt(&engine, &thread, "ignore", 2);
        observe(&mut events, |event| {
            matches!(event, EngineEvent::Thread {
            entry: ThreadLogEntry { event: ThreadEvent::MessageChunk { text }, .. }, ..
        } if text == "0:ignore")
        })
        .await;

        let (at_end, release) = engine.stops.gate_end(after_commit);
        stop(&engine, &thread, 3);
        within(at_end).await.unwrap();
        prompt(&engine, &thread, "next", 4);
        // The engine must have routed the prompt while the old inbox is still
        // open. This second command needs neither the inbox nor the writer.
        engine.send(Command::DiscoverHarnesses).unwrap();
        observe(&mut events, |event| {
            matches!(event, EngineEvent::DiscoveryFinished { .. })
        })
        .await;
        release.send(()).unwrap();

        let first = through_end(&mut events, &thread).await;
        assert!(matches!(
            first.last().unwrap().event,
            ThreadEvent::TurnEnd {
                reason: StopReason::Cancelled,
                ..
            }
        ));
        let receipt = observe(&mut events, |event| {
            matches!(
                event,
                EngineEvent::PromptAccepted {
                    request: RequestId(4),
                    ..
                } | EngineEvent::CommandRejected {
                    request: Some(RequestId(4)),
                    ..
                }
            )
        })
        .await;
        assert!(
            matches!(receipt, EngineEvent::PromptAccepted { thread: ref accepted, .. } if *accepted == thread),
            "{receipt:?}"
        );
        let second = through_end(&mut events, &thread).await;
        assert!(second.iter().any(
            |entry| matches!(&entry.event, ThreadEvent::MessageChunk { text } if text == "1:next")
        ));
    }
}

#[tokio::test]
async fn a_duplicate_start_has_one_thread_and_one_prompt_acceptance() {
    let (blocked, gate) = gate(|event| matches!(event, ThreadEvent::UserMessage { .. }));
    let (engine, mut events) = start(make_engine_config().log_store(Arc::new(gate))).unwrap();
    create(&engine, 1, Some("wait"));
    let release = blocked.entered().await;
    create(&engine, 1, Some("duplicate"));
    release.send(()).unwrap();
    let thread = started(&mut events, 1).await;
    let duplicate = observe(&mut events, |event| {
        matches!(
            event,
            EngineEvent::CommandRejected {
                request: Some(RequestId(1)),
                ..
            } | EngineEvent::ThreadStarted {
                request: Some(RequestId(1)),
                ..
            }
        )
    })
    .await;
    assert!(
        matches!(duplicate, EngineEvent::CommandRejected { reason, .. } if reason.contains("already pending"))
    );
    stop(&engine, &thread, 2);
    let _ = through_end(&mut events, &thread).await;
}

struct HeldDriver(
    Option<(
        tokio::sync::oneshot::Sender<()>,
        std::sync::mpsc::Receiver<()>,
    )>,
);

impl DriverSession for HeldDriver {
    fn supported_permission_mode(&self, mode: PermissionMode) -> Option<PermissionMode> {
        Some(mode)
    }

    fn run_turn(
        &mut self,
        _prompt: Prompt,
        _turn: Turn,
    ) -> BoxFuture<'_, Result<StopReason, DriverError>> {
        if let Some((entered, release)) = self.0.take() {
            tokio::task::block_in_place(|| {
                let _ = entered.send(());
                let _ = release.recv();
            });
        }
        Box::pin(std::future::pending())
    }
}

#[tokio::test]
async fn a_prompt_while_the_driver_is_stopping_is_rejected_with_its_request_id() {
    let (entered, reached) = tokio::sync::oneshot::channel();
    let (release, resume) = std::sync::mpsc::channel();
    let mut config = make_engine_config().cancel_grace(Duration::ZERO);
    let gate = std::sync::Mutex::new(Some((entered, resume)));
    config.drivers.test_driver = Some(Box::new(move || {
        Box::new(HeldDriver(gate.lock().unwrap().take()))
    }));
    let (engine, mut events) = start(config).unwrap();
    create(&engine, 1, None);
    let thread = started(&mut events, 1).await;
    prompt(&engine, &thread, "wait", 2);
    within(reached).await.unwrap();
    stop(&engine, &thread, 3);
    prompt(&engine, &thread, "too early", 4);
    let event = observe(&mut events, |event| {
        matches!(
            event,
            EngineEvent::CommandRejected {
                request: Some(RequestId(4)),
                ..
            } | EngineEvent::PromptAccepted {
                request: RequestId(4),
                ..
            }
        )
    })
    .await;
    release.send(()).unwrap();
    assert!(matches!(event, EngineEvent::CommandRejected {
        kind: RejectionKind::TurnRunning, thread: Some(id), ..
    } if id == thread));
    let first = through_end(&mut events, &thread).await;
    assert!(matches!(
        first.last().unwrap().event,
        ThreadEvent::TurnEnd {
            reason: StopReason::Cancelled,
            detail: Some(_),
            ..
        }
    ));
}

#[tokio::test]
async fn an_idle_driver_retires_and_the_next_prompt_reopens_its_thread() {
    let (retired, mut drops) = mpsc::unbounded_channel();
    let mut config = make_engine_config();
    config.drivers.idle_timeout = Duration::from_millis(80);
    let ids = AtomicUsize::new(0);
    config.drivers.test_driver = Some(Box::new(move || {
        Box::new(TestDriver::new(ids.fetch_add(1, Ordering::Relaxed)).on_drop(retired.clone()))
    }));
    let (engine, mut events) = start(config).unwrap();
    create(&engine, 1, Some("first"));
    let thread = started(&mut events, 1).await;
    let first = through_end(&mut events, &thread).await;
    assert!(first.iter().any(|entry| matches!(&entry.event,
        ThreadEvent::MessageChunk { text } if text == "0:first")));
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(1), drops.recv())
            .await
            .unwrap(),
        Some(0)
    );
    prompt(&engine, &thread, "second", 2);
    let second = through_end(&mut events, &thread).await;
    assert!(second.iter().any(|entry| matches!(&entry.event,
        ThreadEvent::MessageChunk { text } if text == "1:second")));
}

#[tokio::test]
async fn an_idle_driver_stays_open_during_known_background_work() {
    let (retired, mut drops) = mpsc::unbounded_channel();
    let mut config = make_engine_config();
    config.drivers.idle_timeout = Duration::from_millis(60);
    config.drivers.test_driver = Some(Box::new(move || {
        Box::new(TestDriver::new(0).on_drop(retired.clone()))
    }));
    let (engine, mut events) = start(config).unwrap();
    create(&engine, 1, Some("start background"));
    let thread = started(&mut events, 1).await;
    let _ = through_end(&mut events, &thread).await;
    assert!(
        tokio::time::timeout(Duration::from_millis(200), drops.recv())
            .await
            .is_err()
    );
    prompt(&engine, &thread, "end background", 2);
    let _ = through_end(&mut events, &thread).await;
    assert_eq!(within(drops.recv()).await, Some(0));
}
