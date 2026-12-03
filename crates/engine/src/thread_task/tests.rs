mod backpressure;
mod modes;

use super::*;
use std::sync::Arc;

use avcode_events::{DriverSpec, EngineEvent, StopReason, ThreadEvent, ThreadId, ThreadInfo};
use avcode_storage::ThreadRecord;

use crate::driver::BoxFuture;
use crate::driver::{DriverError, Prompt, Turn};
use crate::thread_log::MemoryStore;
use crate::thread_recovery::UNTITLED;
use crate::thread_store::{StorageConfig, ThreadStore};

/// A session that ignores cancellation, as a hung harness would.
struct Stubborn;

impl DriverSession for Stubborn {
    fn supported_permission_mode(&self, requested: PermissionMode) -> Option<PermissionMode> {
        (requested >= PermissionMode::Ask).then_some(requested)
    }

    fn run_turn(
        &mut self,
        _prompt: Prompt,
        turn: Turn,
    ) -> BoxFuture<'_, Result<StopReason, DriverError>> {
        Box::pin(async move {
            turn.emit(ThreadEvent::MessageChunk {
                text: "working".into(),
            });
            std::future::pending().await
        })
    }
}

/// A session that tries to write events reserved for the thread task.
struct Overreaching;

impl DriverSession for Overreaching {
    fn supported_permission_mode(&self, requested: PermissionMode) -> Option<PermissionMode> {
        Some(requested)
    }

    fn run_turn(
        &mut self,
        _prompt: Prompt,
        turn: Turn,
    ) -> BoxFuture<'_, Result<StopReason, DriverError>> {
        Box::pin(async move {
            turn.emit(ThreadEvent::TurnEnd {
                failure: None,
                stop_origin: None,
                reason: StopReason::Completed,
                detail: None,
            });
            turn.emit(ThreadEvent::MessageChunk { text: "hi".into() });
            Err(DriverError::new("harness exited"))
        })
    }
}

/// A session whose reader runs on a task of its own and never stops
/// sending, as a harness flooding its output would.
struct Flooding {
    after_end: Option<(oneshot::Receiver<()>, oneshot::Sender<()>)>,
}

impl DriverSession for Flooding {
    fn supported_permission_mode(&self, requested: PermissionMode) -> Option<PermissionMode> {
        Some(requested)
    }

    fn run_turn(
        &mut self,
        _prompt: Prompt,
        turn: Turn,
    ) -> BoxFuture<'_, Result<StopReason, DriverError>> {
        if let Some((mut after_end, sent)) = self.after_end.take() {
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        biased;
                        signal = &mut after_end => {
                            if signal.is_ok() {
                                turn.emit(ThreadEvent::MessageChunk { text: "after end".into() });
                                let _ = sent.send(());
                            }
                            break;
                        }
                        () = tokio::task::yield_now() => {
                            turn.emit(ThreadEvent::MessageChunk { text: "x".into() });
                        }
                    }
                }
            });
        }
        Box::pin(std::future::pending())
    }
}

async fn spawn(
    session: Box<dyn DriverSession>,
) -> (mpsc::UnboundedSender<ThreadCommand>, crate::EngineEvents) {
    spawn_with_ancestors(session, Vec::new(), tokio::sync::watch::Sender::new(())).await
}

async fn spawn_with_ancestors(
    session: Box<dyn DriverSession>,
    ancestors: Vec<tokio::sync::watch::Receiver<PermissionMode>>,
    changed: tokio::sync::watch::Sender<()>,
) -> (mpsc::UnboundedSender<ThreadCommand>, crate::EngineEvents) {
    spawn_with_store(session, ancestors, changed, Arc::new(MemoryStore)).await
}

async fn spawn_with_store(
    session: Box<dyn DriverSession>,
    ancestors: Vec<tokio::sync::watch::Receiver<PermissionMode>>,
    changed: tokio::sync::watch::Sender<()>,
    store: Arc<dyn crate::thread_log::LogStore>,
) -> (mpsc::UnboundedSender<ThreadCommand>, crate::EngineEvents) {
    spawn_task(session, ancestors, changed, store, false).await
}

async fn spawn_task(
    session: Box<dyn DriverSession>,
    ancestors: Vec<tokio::sync::watch::Receiver<PermissionMode>>,
    changed: tokio::sync::watch::Sender<()>,
    store: Arc<dyn crate::thread_log::LogStore>,
    hold_permission_read: bool,
) -> (mpsc::UnboundedSender<ThreadCommand>, crate::EngineEvents) {
    let (commands, inbox) = mpsc::unbounded_channel();
    let (events_tx, mut events) = crate::event_delivery::channel();
    let id = ThreadId::new("t");
    let (store, _, storage) =
        ThreadStore::start(StorageConfig::Memory(store), events_tx.clone()).unwrap();
    store
        .create(
            ThreadRecord {
                info: ThreadInfo {
                    id: id.clone(),
                    driver: DriverSpec::Unknown,
                    parent: None,
                },
                harness_session_id: None,
                title: UNTITLED.into(),
                model: None,
                working_directory: None,
                permission_mode: PermissionMode::Ask,
                created_at_ms: 0,
                updated_at_ms: 0,
                projection: Default::default(),
            },
            Vec::new(),
            None,
        )
        .await
        .unwrap();
    while events.try_recv().is_some() {}
    let mut log = ThreadLogRecorder::new(id, store, None, events_tx);
    if hold_permission_read {
        log.hold_permission_read_for_test();
    }
    let mode = ThreadMode::new(
        tokio::sync::watch::Sender::new(PermissionMode::Ask),
        ancestors,
        changed,
        crate::thread_folder::ThreadFolder::Scripted,
        None,
        SessionModes::read(&*session),
    );
    let task = ThreadTask::new(session, inbox, log, mode, Duration::from_millis(50));
    tokio::spawn(async move {
        Box::pin(task.run()).await;
        drop(storage);
    });
    (commands, events)
}

#[tokio::test]
async fn output_answers_and_stop_progress_while_a_permission_read_is_held() {
    let (commands, mut events) = spawn_task(
        Box::new(Stubborn),
        Vec::new(),
        tokio::sync::watch::Sender::new(()),
        Arc::new(MemoryStore),
        true,
    )
    .await;
    tokio::time::timeout(Duration::from_secs(1), async {
        commands
            .send(
                ThreadAction::Prompt {
                    text: "go".into(),
                    recorded: None,
                }
                .into(),
            )
            .unwrap();
        assert!(matches!(
            next_thread_event(&mut events).await,
            ThreadEvent::UserMessage { .. }
        ));
        assert!(matches!(
            next_thread_event(&mut events).await,
            ThreadEvent::MessageChunk { .. }
        ));
        commands
            .send(ThreadCommand {
                action: ThreadAction::AnswerPermission {
                    id: PermissionId::new("gone"),
                    outcome: PermissionOutcome::Cancelled,
                    reviewed_through: None,
                    fixture_permission: false,
                },
                request: Some(RequestId(96)),
                stop: None,
            })
            .unwrap();
        assert!(matches!(
            next_non_summary(&mut events).await,
            Some(EngineEvent::CommandRejected {
                request: Some(RequestId(96)),
                kind: RejectionKind::PermissionNotWaiting,
                ..
            })
        ));
        commands.send(ThreadAction::Cancel.into()).unwrap();
        assert_eq!(
            next_thread_event(&mut events).await,
            ThreadEvent::TurnStopRequested
        );
    })
    .await
    .expect("the thread must progress without waiting for the held read");
}

async fn next_non_summary(events: &mut crate::EngineEvents) -> Option<EngineEvent> {
    loop {
        let event = events.recv().await;
        if !matches!(event, Some(EngineEvent::ThreadSummaryChanged { .. })) {
            return event;
        }
    }
}

async fn next_thread_event(events: &mut crate::EngineEvents) -> ThreadEvent {
    loop {
        let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .expect("an event in time")
            .expect("the thread task is alive");
        if let EngineEvent::Thread { entry, .. } = event {
            return entry.event;
        }
    }
}

#[tokio::test]
async fn a_driver_that_ignores_cancel_is_stopped_after_the_grace_period() {
    let (commands, mut events) = spawn(Box::new(Stubborn)).await;
    commands
        .send(
            ThreadAction::Prompt {
                text: "go".into(),
                recorded: None,
            }
            .into(),
        )
        .unwrap();
    assert!(matches!(
        next_thread_event(&mut events).await,
        ThreadEvent::UserMessage { .. }
    ));
    assert!(matches!(
        next_thread_event(&mut events).await,
        ThreadEvent::MessageChunk { .. }
    ));

    commands.send(ThreadAction::Cancel.into()).unwrap();
    assert_eq!(
        next_thread_event(&mut events).await,
        ThreadEvent::TurnStopRequested
    );
    let ThreadEvent::TurnEnd { reason, detail, .. } = next_thread_event(&mut events).await else {
        panic!("expected the turn to end");
    };
    assert_eq!(reason, StopReason::Cancelled);
    assert!(detail.is_some());

    // The engine must reopen the saved thread with a different driver session.
    tokio::time::timeout(Duration::from_secs(5), commands.closed())
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_flooding_driver_cannot_delay_a_cancel() {
    let (release, after_end) = oneshot::channel();
    let (sent, finished) = oneshot::channel();
    let (commands, mut events) = spawn(Box::new(Flooding {
        after_end: Some((after_end, sent)),
    }))
    .await;
    commands
        .send(
            ThreadAction::Prompt {
                text: "go".into(),
                recorded: None,
            }
            .into(),
        )
        .unwrap();
    assert!(matches!(
        next_thread_event(&mut events).await,
        ThreadEvent::UserMessage { .. }
    ));
    assert!(matches!(
        next_thread_event(&mut events).await,
        ThreadEvent::MessageChunk { .. }
    ));

    commands.send(ThreadAction::Cancel.into()).unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let ThreadEvent::TurnEnd { reason, .. } = next_thread_event(&mut events).await {
                return reason;
            }
        }
    })
    .await
    .expect("the turn ends although the driver keeps sending");
    assert_eq!(ended, StopReason::Cancelled);

    release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), finished)
        .await
        .unwrap()
        .unwrap();
    while let Some(event) = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .unwrap()
    {
        assert!(
            !matches!(event, EngineEvent::Thread { .. }),
            "nothing is recorded after the turn end: {event:?}"
        );
    }
}

#[tokio::test]
async fn reserved_events_from_a_driver_are_dropped_and_errors_fail_the_turn() {
    let (commands, mut events) = spawn(Box::new(Overreaching)).await;
    commands
        .send(
            ThreadAction::Prompt {
                text: "go".into(),
                recorded: None,
            }
            .into(),
        )
        .unwrap();
    assert!(matches!(
        next_thread_event(&mut events).await,
        ThreadEvent::UserMessage { .. }
    ));
    assert_eq!(
        next_thread_event(&mut events).await,
        ThreadEvent::MessageChunk { text: "hi".into() }
    );
    assert_eq!(
        next_thread_event(&mut events).await,
        ThreadEvent::TurnEnd {
            failure: None,
            stop_origin: None,
            reason: StopReason::Failed,
            detail: Some("harness exited".into()),
        }
    );
}

struct EndsOnCancel;

impl DriverSession for EndsOnCancel {
    fn supported_permission_mode(&self, requested: PermissionMode) -> Option<PermissionMode> {
        Some(requested)
    }

    fn run_turn(
        &mut self,
        _: Prompt,
        turn: Turn,
    ) -> BoxFuture<'_, Result<StopReason, DriverError>> {
        Box::pin(async move {
            turn.emit(ThreadEvent::MessageChunk {
                text: "working".into(),
            });
            turn.cancelled().await;
            Ok(StopReason::Cancelled)
        })
    }
}

struct ExcessOutput {
    by_bytes: bool,
}

impl DriverSession for ExcessOutput {
    fn supported_permission_mode(&self, requested: PermissionMode) -> Option<PermissionMode> {
        Some(requested)
    }

    fn run_turn(
        &mut self,
        _prompt: Prompt,
        turn: Turn,
    ) -> BoxFuture<'_, Result<StopReason, DriverError>> {
        Box::pin(async move {
            if self.by_bytes {
                turn.emit(ThreadEvent::ThoughtChunk {
                    text: "x".repeat(17 * 1024 * 1024),
                });
            } else {
                for _ in 0..10_000 {
                    turn.output_ready().await;
                    turn.emit(ThreadEvent::ThoughtChunk { text: "x".into() });
                }
            }
            let _reply =
                turn.request_permission(avcode_events::ToolCallId::new("preserved"), vec![]);
            Ok(StopReason::Completed)
        })
    }
}

#[tokio::test]
async fn over_cap_frame_marks_output_incomplete_and_keeps_decision_requests() {
    for by_bytes in [false, true] {
        let (commands, mut events) = spawn(Box::new(ExcessOutput { by_bytes })).await;
        commands
            .send(
                ThreadAction::Prompt {
                    text: "go".into(),
                    recorded: None,
                }
                .into(),
            )
            .unwrap();
        let mut permission = None;
        let mut incomplete = false;
        loop {
            match next_thread_event(&mut events).await {
                ThreadEvent::PermissionRequest { id, .. } => permission = Some(id),
                ThreadEvent::PermissionResolved { id, outcome, .. } => {
                    assert_eq!(permission.as_ref(), Some(&id));
                    assert_eq!(outcome, PermissionOutcome::Cancelled);
                }
                ThreadEvent::EngineNotice { text } if text.contains("output is incomplete") => {
                    incomplete = true;
                }
                ThreadEvent::TurnEnd { reason, .. } => {
                    assert_eq!(reason, StopReason::Completed, "by_bytes={by_bytes}");
                    assert_eq!(incomplete, by_bytes);
                    assert!(permission.is_some());
                    break;
                }
                _ => {}
            }
        }
    }
}
