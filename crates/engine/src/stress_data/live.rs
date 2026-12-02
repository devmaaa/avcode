//! A scripted stream which can progress while a permission request waits.

use crate::driver::{DriverError, PermissionDetails, Turn};
use avcode_events::{ThreadEvent, ToolCall, ToolCallId, ToolKind};

pub(crate) async fn play(turn: &Turn, chunks: usize) -> Result<bool, DriverError> {
    let tool = ToolCallId::new("stress-review");
    turn.emit(ThreadEvent::ToolCall(ToolCall::new(
        tool.clone(),
        "Read the result",
        ToolKind::Read,
    )));
    let options = super::events::permission_options();
    let answer = turn.request_permission_with_details(
        tool,
        options,
        None,
        PermissionDetails::default().prepared(),
    );
    for index in 0..chunks {
        if index.is_multiple_of(32) {
            turn.output_ready().await;
            if turn.is_cancelled() {
                return Ok(false);
            }
        }
        if index.is_multiple_of(128) {
            turn.emit(ThreadEvent::MessageItem {
                id: format!("streamed-answer-{index}"),
            });
        }
        turn.emit(super::chunk(super::SEED, index, true));
    }
    turn.emit(ThreadEvent::EngineNotice {
        text: "Generated stream reached its final chunk.".into(),
    });
    turn.flush_output().await?;
    let _ = answer.await;
    Ok(true)
}
