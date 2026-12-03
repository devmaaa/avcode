//! Permission mode support and limits during a turn.

use super::*;

#[tokio::test]
async fn an_unsupported_choice_clears_an_earlier_waiting_widening() {
    let (commands, mut events) = spawn(Box::new(Stubborn)).await;
    commands
        .send(ThreadAction::SetPermissionMode(PermissionMode::FullAccess).into())
        .unwrap();
    assert_eq!(
        next_thread_event(&mut events).await,
        ThreadEvent::PermissionModeWaiting {
            requested: PermissionMode::FullAccess
        }
    );
    commands
        .send(ThreadAction::SetPermissionMode(PermissionMode::ReadOnly).into())
        .unwrap();
    assert!(matches!(
        next_thread_event(&mut events).await,
        ThreadEvent::PermissionModeChanged {
            effective: PermissionMode::Ask,
            ..
        }
    ));
    assert!(matches!(
        next_non_summary(&mut events).await.unwrap(),
        EngineEvent::CommandRejected {
            kind: RejectionKind::PermissionModeUnsupported,
            ..
        }
    ));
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
}

#[tokio::test]
async fn an_unsupported_ancestor_limit_fails_a_running_turn() {
    let parent = tokio::sync::watch::Sender::new(PermissionMode::FullAccess);
    let changed = tokio::sync::watch::Sender::new(());
    let (commands, mut events) = spawn_with_ancestors(
        Box::new(Stubborn),
        vec![parent.subscribe()],
        changed.clone(),
    )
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
    parent.send_replace(PermissionMode::ReadOnly);
    changed.send_replace(());
    assert!(matches!(
        next_thread_event(&mut events).await,
        ThreadEvent::PermissionModeChanged {
            effective: PermissionMode::ReadOnly,
            ..
        }
    ));
    assert!(matches!(next_thread_event(&mut events).await,
        ThreadEvent::TurnEnd { reason: StopReason::Failed, detail: Some(detail), .. }
        if detail.contains("narrower permission mode")
    ));
    assert!(next_non_summary(&mut events).await.is_none());
}

struct ModeBlind;

impl DriverSession for ModeBlind {
    fn run_turn(&mut self, _: Prompt, _: Turn) -> BoxFuture<'_, Result<StopReason, DriverError>> {
        Box::pin(async { Ok(StopReason::Completed) })
    }
}

#[tokio::test]
async fn a_driver_without_mode_support_cannot_start_a_turn() {
    let (commands, mut events) = spawn(Box::new(ModeBlind)).await;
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
        next_non_summary(&mut events).await.unwrap(),
        EngineEvent::CommandRejected {
            kind: RejectionKind::PermissionModeUnsupported,
            ..
        }
    ));
}

#[tokio::test]
async fn a_driver_that_ignores_live_mode_changes_is_checked_after_the_turn() {
    let (commands, mut events) = spawn(Box::new(EndsOnCancel)).await;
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
        .send(ThreadAction::SetPermissionMode(PermissionMode::ReadOnly).into())
        .unwrap();
    assert!(matches!(
        next_thread_event(&mut events).await,
        ThreadEvent::PermissionModeChanged {
            effective: PermissionMode::ReadOnly,
            ..
        }
    ));
    commands.send(ThreadAction::Cancel.into()).unwrap();
    assert_eq!(
        next_thread_event(&mut events).await,
        ThreadEvent::TurnStopRequested
    );
    assert!(matches!(
        next_thread_event(&mut events).await,
        ThreadEvent::TurnEnd {
            reason: StopReason::Cancelled,
            ..
        }
    ));
    assert!(matches!(
        next_non_summary(&mut events).await.unwrap(),
        EngineEvent::CommandRejected {
            kind: RejectionKind::PermissionModeUnsupported,
            ..
        }
    ));
    assert!(next_non_summary(&mut events).await.is_none());
}
