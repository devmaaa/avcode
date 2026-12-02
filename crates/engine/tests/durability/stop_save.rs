//! A stop recorded before a turn's end that could not be saved never reads
//! as "Stopping": not live, and not after a restart.

use avcode_events::{ThreadActivity, TurnEnding};
use rusqlite::Connection;

use super::*;

#[tokio::test]
async fn a_failed_end_save_after_a_stop_reads_as_the_ending_live_and_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    let (engine, mut events) =
        start(config(&path).script("permission", permission_script())).unwrap();
    let (thread, _) = create(&engine, &mut events, 1, "permission", None).await;
    prompt(&engine, &thread, "Edit it");
    loop {
        if let ThreadEvent::PermissionRequest { .. } = live(&mut events, &thread).await.event {
            break;
        }
    }
    let raw = Connection::open(&path).unwrap();
    raw.execute_batch(
        "CREATE TRIGGER refuse_end BEFORE INSERT ON thread_log
         WHEN json_extract(NEW.event_json, '$.type') = 'turn_end'
         BEGIN SELECT RAISE(ABORT, 'injected end failure'); END;",
    )
    .unwrap();
    let _ = engine.send(Command::CancelTurn {
        request: None,
        thread: thread.clone(),
    });
    // Every summary the app is sent until the failed one, and the failed one.
    let mut stop_recorded = false;
    let published = tokio::time::timeout(WAIT, async {
        loop {
            match events.recv().await.unwrap() {
                EngineEvent::Thread { entry, .. }
                    if entry.event == ThreadEvent::TurnStopRequested =>
                {
                    stop_recorded = true;
                }
                EngineEvent::ThreadSummaryChanged { summary }
                    if summary.info.id == thread && summary.activity == ThreadActivity::Failed =>
                {
                    break summary;
                }
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    assert!(stop_recorded, "the stop was saved before the end failed");
    assert!(!published.stop_requested, "a dead turn is not stopping");
    let listed = list(&engine, &mut events)
        .await
        .into_iter()
        .find(|summary| summary.info.id == thread)
        .unwrap();
    assert_eq!(listed.activity, ThreadActivity::Failed);
    assert!(!listed.stop_requested);
    drop(engine);

    raw.execute_batch("DROP TRIGGER refuse_end").unwrap();
    let (engine, mut events) = start(config(&path)).unwrap();
    let repaired = list(&engine, &mut events)
        .await
        .into_iter()
        .find(|summary| summary.info.id == thread)
        .unwrap();
    assert!(!repaired.stop_requested);
    assert_eq!(repaired.activity, ThreadActivity::Interrupted);
    assert_eq!(
        repaired.last_turn_end,
        Some(TurnEnding {
            reason: StopReason::Interrupted,
            origin: None,
        })
    );
    let log = replay(&engine, &mut events, &thread, None).await;
    let facts = log
        .iter()
        .filter(|entry| entry.event == ThreadEvent::TurnStopRequested)
        .count();
    assert_eq!(facts, 1, "the log keeps the fact for the repair");
}
