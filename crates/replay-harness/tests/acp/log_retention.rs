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
                page: Some(ReplayPage { before, limit: 2 }),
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
