use super::*;

#[tokio::test]
async fn a_blocking_replay_can_write_before_reading_the_rest_of_a_large_prompt() {
    let prompt = backpressure_support::large_prompt();
    let noise = frame(&json!({"method":"replay/ping","params":{"pad":"x".repeat(4096)}}));
    let mut replay = Replay::start(&[
        json!({"read_input_prefix":4096}),
        backpressure_support::repeat(&noise, 256),
        turn(3, &prompt),
        turn_reply(3, "turn-1"),
        turn_end("turn-1", "completed"),
    ])
    .await;
    replay.prompt(&prompt);
    end(&replay.until_end().await, StopReason::Completed);
}

#[tokio::test]
async fn a_partial_prompt_is_uncertain_and_retires_the_connection() {
    let mut replay = Replay::start(&backpressure_support::close_during_write()).await;
    replay.prompt(&backpressure_support::large_prompt());
    let events = replay.until_end().await;
    assert!(
        end(&events, StopReason::Failed)
            .unwrap()
            .contains("may have received part")
    );
    backpressure_support::assert_retired(replay.directory.path()).await;
}

#[tokio::test]
async fn one_codex_frame_over_the_event_cap_saves_its_prefix_and_keeps_reading() {
    let oversized = frame(&json!({"method":"item/completed","params":{
        "threadId":SESSION,"turnId":"turn-1","item":{"id":"thought","type":"reasoning",
            "summary":vec!["thought"; 9_000],"content":[]}
    }}));
    let after = frame(&json!({"method":"item/agentMessage/delta","params":{
        "threadId":SESSION,"turnId":"turn-1","itemId":"answer","delta":"after over-cap frame"
    }}));
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        oversized,
        after,
        turn_end("turn-1", "completed"),
    ])
    .await;
    replay.prompt(PROMPT);
    backpressure_support::assert_incomplete_then_completed(&mut replay.events).await;
}
