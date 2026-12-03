use std::sync::Arc;

use avcode_engine::{LogError, LogStore, ThreadLog};

use super::*;

#[derive(Debug)]
struct UnwritableLog;

impl LogStore for UnwritableLog {
    fn open(&self, _: &ThreadId) -> Result<Box<dyn ThreadLog>, LogError> {
        Err(LogError::new("cannot open a new thread log"))
    }
}

#[tokio::test]
async fn a_failed_start_save_rejects_the_original_request_as_storage() {
    let (engine, mut events) =
        start(EngineConfig::default().log_store(Arc::new(UnwritableLog))).unwrap();
    let _ = engine.send(Command::StartThread {
        choice: Default::default(),
        initial_prompt: None,
        request: RequestId(7),
        driver: scripted(MARKDOWN_TOUR),
        parent: None,
        working_directory: None,
        permission_mode: PermissionMode::Ask,
    });
    assert!(matches!(
        next(&mut events).await,
        EngineEvent::CommandRejected {
            thread: None,
            request: Some(RequestId(7)),
            kind: RejectionKind::Storage,
            ..
        }
    ));
}

/// Every engine event up to and including the first one `stop` accepts.
async fn events_until(
    events: &mut EngineEvents,
    stop: impl Fn(&EngineEvent) -> bool,
) -> Vec<EngineEvent> {
    tokio::time::timeout(PATIENCE, async {
        let mut seen = Vec::new();
        loop {
            let event = events.recv().await.expect("the engine is running");
            let done = stop(&event);
            seen.push(event);
            if done {
                return seen;
            }
        }
    })
    .await
    .expect("an engine event in time")
}

#[tokio::test]
async fn a_rename_past_the_title_limit_is_refused_and_changes_nothing() {
    use avcode_events::MAX_THREAD_TITLE_CHARS;

    let (engine, mut events) = start(EngineConfig::default()).unwrap();
    let (thread, _) = start_thread(&engine, &mut events, MARKDOWN_TOUR, 1).await;
    // Counted in characters: 120 two-byte characters fit, one more does not.
    let longest = "é".repeat(MAX_THREAD_TITLE_CHARS);
    let _ = engine.send(Command::RenameThread {
        thread: thread.clone(),
        title: format!("{longest}x"),
        request: Some(RequestId(2)),
    });
    let seen = events_until(&mut events, |event| {
        matches!(
            event,
            EngineEvent::CommandRejected {
                request: Some(RequestId(2)),
                ..
            }
        )
    })
    .await;
    assert!(matches!(
        seen.last(),
        Some(EngineEvent::CommandRejected {
            kind: RejectionKind::TitleTooLong,
            thread: Some(rejected),
            ..
        }) if *rejected == thread
    ));
    assert!(
        !seen.iter().any(|event| matches!(event,
            EngineEvent::ThreadSummaryChanged { summary } if summary.title_is_manual)),
        "the refused rename changed nothing"
    );
    let _ = engine.send(Command::RenameThread {
        thread: thread.clone(),
        title: format!(" {longest} "),
        request: Some(RequestId(3)),
    });
    let seen = events_until(&mut events, |event| {
        matches!(event, EngineEvent::ThreadSummaryChanged { summary } if summary.title_is_manual)
    })
    .await;
    assert!(matches!(seen.last(),
        Some(EngineEvent::ThreadSummaryChanged { summary }) if summary.title == longest));
}
