use tokio::sync::watch;

use super::*;

#[tokio::test]
async fn repeated_stop_receipts_name_the_same_thread_while_the_driver_is_stopping() {
    let (allow_end, wait_for_end) = watch::channel(false);
    let (ready, mut driver_ready) = mpsc::unbounded_channel();
    let (cancelled, mut driver_cancelled) = mpsc::unbounded_channel();
    let mut config = make_engine_config();
    config.drivers.test_driver = Some(Box::new(move || {
        Box::new(
            TestDriver::new(0)
                .observed(ready.clone(), cancelled.clone())
                .stop_after(wait_for_end.clone()),
        )
    }));
    let (engine, mut events) = start(config).unwrap();
    create(&engine, 1, None);
    let thread = started(&mut events, 1).await;
    prompt(&engine, &thread, "wait", 2);
    assert_eq!(within(driver_ready.recv()).await.as_deref(), Some("wait"));
    stop(&engine, &thread, 3);
    assert_eq!(
        within(driver_cancelled.recv()).await.as_deref(),
        Some("wait")
    );
    stop(&engine, &thread, 4);
    for request in [RequestId(3), RequestId(4)] {
        let receipt = observe(&mut events, |event| {
            matches!(event, EngineEvent::TurnStopAccepted { .. })
        })
        .await;
        assert_eq!(
            receipt,
            EngineEvent::TurnStopAccepted {
                thread: Some(thread.clone()),
                request
            }
        );
    }
    allow_end.send(true).unwrap();
    let entries = through_end(&mut events, &thread).await;
    assert!(matches!(
        entries.last(),
        Some(ThreadLogEntry {
            event: ThreadEvent::TurnEnd {
                reason: StopReason::Cancelled,
                detail: None,
                ..
            },
            ..
        })
    ));
    // Two stops of one turn wrote one fact, before its end.
    let log = replay(&engine, &mut events, &thread, None).await;
    let facts: Vec<_> = log
        .iter()
        .filter(|entry| entry.event == ThreadEvent::TurnStopRequested)
        .collect();
    assert_eq!(facts.len(), 1);
    assert!(facts[0].seq < entries.last().unwrap().seq);
}
