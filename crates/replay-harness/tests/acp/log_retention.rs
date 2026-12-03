use avcode_events::ReplayPage;

use super::*;

#[tokio::test]
async fn an_accepted_large_acp_reply_is_complete_after_a_paged_reopen() {
    // A generated large update using the message shape in the ACP turn recording.
    let output = format!("{}\nDone.", "🦀\n".repeat(60_000));
    let mut replay = Replay::start(|dir| turn(dir, &[message(&output), completed(4)])).await;
    replay.prompt(PROMPT);
    let live = replay.until_end().await;
    assert_eq!(text(&live), output);

    let Replay {
        directory,
        engine,
        thread,
        ..
    } = replay;
    drop(engine);
    let (engine, mut events) = start(config(directory.path())).unwrap();
    let mut before = None;
    let mut restored = Vec::new();
    loop {
        engine
            .send(Command::ReplayThread {
                thread: thread.clone(),
                after: None,
                request: Some(RequestId(91)),
                page: Some(ReplayPage {
                    before,
                    limit: 2,
                    forward: false,
                }),
            })
            .unwrap();
        let EngineEvent::ThreadReplayPage {
            thread: from,
            page,
            request: Some(RequestId(91)),
        } = next(&mut events).await
        else {
            panic!("expected a page");
        };
        assert_eq!(from, thread);
        assert!(page.gaps.is_empty());
        restored.extend(page.entries.into_iter().rev().map(|entry| entry.event));
        before = page.older_before;
        if before.is_none() {
            break;
        }
    }
    restored.reverse();
    assert_eq!(text(&restored), output);
    assert!(matches!(
        restored.last(),
        Some(ThreadEvent::TurnEnd {
            reason: StopReason::Completed,
            ..
        })
    ));
}

#[tokio::test]
async fn replay_keeps_the_compaction_row_and_its_retained_summary() {
    let mut replay = Replay::start(|dir| turn(dir, &[
        message("Before compaction."),
        update(&json!({"sessionUpdate":"compaction_update","compactionId":"save","status":"in_progress"})),
        update(&json!({"sessionUpdate":"compaction_summary_chunk","compactionId":"save",
            "content":{"type":"text","text":"Retained instructions."}})),
        update(&json!({"sessionUpdate":"compaction_update","compactionId":"save","status":"completed"})),
        message("After compaction."),
        completed(4),
    ])).await;
    replay.prompt(PROMPT);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    replay
        .engine
        .send(Command::ReplayThread {
            thread: replay.thread.clone(),
            after: None,
            page: None,
            request: None,
        })
        .unwrap();
    let entries = loop {
        if let EngineEvent::ThreadReplay { entries, .. } = next(&mut replay.events).await {
            break entries;
        }
    };
    let row = entries
        .iter()
        .find_map(|entry| match &entry.event {
            ThreadEvent::ToolCall(call) if call.title == "Context compaction" => {
                Some((entry.seq, &call.id))
            }
            _ => None,
        })
        .expect("saved compaction row");
    assert!(entries.iter().any(|entry| entry.seq > row.0 && matches!(
        &entry.event, ThreadEvent::ToolCallUpdate(update)
        if &update.id == row.1 && update.content.as_ref().is_some_and(|content|
            content.contains(&avcode_events::ToolCallContent::Text { text: "Retained instructions.".into() }))
    )));
}
