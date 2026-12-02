use super::*;

#[tokio::test]
async fn a_blocking_replay_can_write_before_reading_the_rest_of_a_large_prompt() {
    let prompt = backpressure_support::large_prompt();
    let noise = frame(
        &json!({"type":"system","subtype":"status","permissionMode":"default","pad":"x".repeat(4096)}),
    );
    let mut replay = Replay::start(&[
        json!({"read_input_prefix":4096}),
        backpressure_support::repeat(&noise, 256),
        message(&prompt),
        started("prompt"),
        emit("follow-up.ndjson"),
    ])
    .await;
    replay.prompt(&prompt);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn a_partial_prompt_is_uncertain_and_retires_the_connection() {
    let mut replay = Replay::start(&backpressure_support::close_during_write()).await;
    replay.prompt(&backpressure_support::large_prompt());
    let events = replay.until_end().await;
    let detail = end(&events, StopReason::Failed).unwrap();
    assert!(
        detail.contains("may have received") || detail.contains("could not confirm"),
        "{detail}"
    );
    backpressure_support::assert_retired(replay.directory.path()).await;
}

#[tokio::test]
async fn one_claude_frame_over_the_event_cap_saves_its_prefix_and_keeps_reading() {
    let oversized = frame(&json!({"type":"assistant","message":{"id":"main",
        "content":vec![json!({"type":"text","text":"p"}); 9_000]
    }}));
    let after = frame(&json!({"type":"assistant","message":{"id":"next",
        "content":[{"type":"text","text":"after over-cap frame"}]
    }}));
    let mut replay = Replay::start(&[
        message(PROMPT),
        started("prompt"),
        oversized,
        after,
        emit("follow-up.ndjson"),
    ])
    .await;
    replay.prompt(PROMPT);
    backpressure_support::assert_incomplete_then_completed(&mut replay.events).await;
}
