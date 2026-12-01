//! Real stdio framing and exit ordering with a replay harness.

use super::*;

#[tokio::test]
async fn a_final_crlf_result_buffered_before_process_exit_completes_the_turn() {
    let chunk = message("Before exit.");
    let result = completed(4);
    let crlf = |step: &Value| {
        let line = step["stdout"].as_str().unwrap().trim_end_matches('\n');
        json!({"stdout":format!("{line}\r\n")})
    };
    let mut replay =
        Replay::start(|project| turn(project, &[crlf(&chunk), crlf(&result), json!({"exit":23})]))
            .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(end(&events, StopReason::Completed), None);
    assert_eq!(text(&events), "Before exit.");
}
