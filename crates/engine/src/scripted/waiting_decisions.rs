//! Prepared decisions that stay open while the scripted driver streams work.

use avcode_events::{
    Question, QuestionRequest, ThreadEvent, ToolCall, ToolCallId, ToolCallUpdate, ToolKind,
    ToolStatus,
};

use crate::driver::{DriverError, PermissionDetails, Turn};

pub(super) async fn play(turn: &Turn, entries: usize) -> Result<bool, DriverError> {
    let tool = ToolCallId::new("waiting-review");
    let mut call = ToolCall::new(tool.clone(), "Prepared command", ToolKind::Execute);
    call.raw_input = Some(r#"{"command":"printf first-version"}"#.into());
    turn.emit(ThreadEvent::ToolCall(call));
    let permission = turn.request_permission_with_details(
        tool.clone(),
        super::catalogue::permission_options(false),
        None,
        PermissionDetails {
            kind: ToolKind::Execute,
            ..Default::default()
        }
        .prepared(),
    );
    let question = turn.request_question(
        "review-question".into(),
        QuestionRequest {
            questions: vec![Question {
                key: "note".into(),
                text: "Keep this unsent note while paging?".into(),
                required: true,
                free_text: true,
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    for index in 0..entries {
        if index % 32 == 0 {
            turn.output_ready().await;
            if turn.is_cancelled() {
                return Ok(false);
            }
        }
        let mut call = ToolCall::new(
            ToolCallId::new(format!("side-work-{index}")),
            "Other work",
            ToolKind::Read,
        );
        call.status = ToolStatus::Completed;
        turn.emit(ThreadEvent::ToolCall(call));
    }
    turn.flush_output().await?;
    let _ = question.await;
    let mut update = ToolCallUpdate::new(tool);
    update.raw_input = Some(r#"{"command":"printf second-version"}"#.into());
    turn.emit(ThreadEvent::ToolCallUpdate(update));
    let _ = permission.await;
    Ok(true)
}
