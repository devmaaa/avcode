//! Applies out-of-turn activity without opening another turn.

use avcode_events::ThreadEvent;

use crate::driver::DriverSession;
use crate::thread_log::LogError;

use super::ThreadTask;

pub(super) async fn next(session: &mut Option<Box<dyn DriverSession>>) -> Vec<ThreadEvent> {
    match session.as_mut() {
        Some(session) => session.next_native_events().await,
        None => std::future::pending().await,
    }
}

impl ThreadTask {
    pub(super) async fn record_native(
        &mut self,
        mut events: Vec<ThreadEvent>,
    ) -> Result<bool, LogError> {
        events.retain(|event| {
            matches!(
                event,
                ThreadEvent::NativeSubagentEntry { .. }
                    | ThreadEvent::NativeTimelineGap { .. }
                    | ThreadEvent::Subagent { .. }
                    | ThreadEvent::ToolCall(_)
                    | ThreadEvent::QuestionDeclined { .. }
            )
        });
        if !events.is_empty() {
            self.log.record_batch(events).await?;
        }
        Ok(true)
    }
}
