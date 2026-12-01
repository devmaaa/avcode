use super::*;

#[tokio::test]
async fn a_running_child_publishes_a_bounded_tool_title_and_clears_it_on_end() {
    let prefix = "א".repeat(78);
    let label = format!("{prefix}👩🏽‍💻 note\nsecond line");
    let id = ToolCallId::new("read");
    let call = ToolCall::new(id.clone(), label, ToolKind::Read);
    let script = Script::new()
        .emit(Duration::ZERO, ThreadEvent::ToolCall(call))
        .emit(
            Duration::ZERO,
            ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(id.clone()).status(ToolStatus::InProgress),
            ),
        )
        .emit(
            Duration::ZERO,
            ThreadEvent::MessageChunk {
                text: "answer".into(),
            },
        )
        .emit(
            Duration::ZERO,
            ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(id.clone()).status(ToolStatus::InProgress),
            ),
        )
        .ask_permission(Duration::ZERO, id, vec![allow_option()]);
    let directory = tempfile::tempdir().unwrap();
    let (engine, mut events) = start(
        EngineConfig::default()
            .database_path(directory.path().join("active.sqlite"))
            .script("active", script),
    )
    .unwrap();
    engine
        .send(start_command(1, None, MARKDOWN_TOUR, None))
        .unwrap();
    let parent = started(&mut events).await;
    engine
        .send(start_command(2, Some(parent), "active", Some("Start")))
        .unwrap();
    let child = started(&mut events).await;
    let running = changed(&mut events, &child, |row| row.active_step.is_some()).await;
    assert_eq!(running.active_step, Some(format!("{prefix}…")));
    let waiting = changed(&mut events, &child, |row| {
        row.activity == ThreadActivity::WaitingForPermission
    })
    .await;
    assert_eq!(waiting.activity_order, running.activity_order + 1);
    assert_eq!(waiting.active_step, running.active_step);
    engine
        .send(Command::CancelTurn {
            thread: child.clone(),
            request: None,
        })
        .unwrap();
    loop {
        if let EngineEvent::ThreadSummaryChanged { summary } = receive(&mut events).await
            && summary.info.id == child
            && summary.activity == ThreadActivity::Idle
        {
            assert_eq!(summary.active_step, None);
            break;
        }
    }
}
