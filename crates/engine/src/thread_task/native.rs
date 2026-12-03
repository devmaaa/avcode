//! Applies out-of-turn activity without opening another turn.

use avcode_events::{RejectionKind, ThreadEvent, ToolStatus};

use crate::driver::{DriverSession, IdleDecision, IdleOutput};
use crate::thread_log::LogError;

use super::ThreadTask;

pub(super) async fn next(session: &mut Option<Box<dyn DriverSession>>) -> IdleOutput {
    let Some(session) = session.as_mut() else {
        return std::future::pending().await;
    };
    loop {
        let output = session.next_idle().await;
        if !matches!(&output, IdleOutput::Events(events) if events.is_empty()) {
            return output;
        }
        // Unowned frames do not reset the thread's idle deadline.
        tokio::task::yield_now().await;
    }
}

impl ThreadTask {
    pub(super) async fn stop_background(&mut self) -> Result<(), LogError> {
        if (self.background.is_known()
            || self.idle_permissions.is_waiting()
            || self.async_questions.is_waiting())
            && let Some(session) = &mut self.session
            && let Some(events) = session.stop_idle().await
        {
            self.record_idle(IdleOutput::SessionClosed(events)).await?;
            self.log.background_stop_accepted().await;
        } else {
            self.log
                .reject(RejectionKind::NoTurnRunning, "no turn is running")
                .await;
        }
        Ok(())
    }

    pub(super) async fn record_idle(&mut self, output: IdleOutput) -> Result<bool, LogError> {
        match output {
            IdleOutput::Events(events) => self.record_native(events).await,
            IdleOutput::Decision(decision) => {
                match *decision {
                    IdleDecision::Permission(event, request) => {
                        self.record_native(vec![*event]).await?;
                        let refused = request.options.is_empty();
                        self.idle_permissions
                            .ask(&mut self.log, request, &self.mode, refused)
                            .await?;
                    }
                    IdleDecision::Question(request) => {
                        self.async_questions
                            .ask_async(&mut self.log, request, false)
                            .await?;
                    }
                }
                Ok(true)
            }
            IdleOutput::WithdrawDecision(key) => {
                self.idle_permissions.withdraw(&mut self.log, &key).await?;
                self.async_questions.withdraw(&mut self.log, &key).await?;
                Ok(true)
            }
            IdleOutput::SessionClosed(events) => {
                self.idle_permissions.cancel(&mut self.log).await?;
                self.background = Default::default();
                std::mem::take(&mut self.async_questions)
                    .end(&mut self.log)
                    .await?;
                self.record_native(events).await
            }
            IdleOutput::AsyncAnswer(prompt) => self.start_prompt(prompt, None, None).await,
        }
    }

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
                    | ThreadEvent::ToolCallUpdate(_)
                    | ThreadEvent::QuestionDeclined { .. }
                    | ThreadEvent::EngineNotice { .. }
                    | ThreadEvent::ToolServerUnavailable
                    | ThreadEvent::MessageItem { .. }
                    | ThreadEvent::MessageChunk { .. }
                    | ThreadEvent::ThoughtItem { .. }
                    | ThreadEvent::ThoughtChunk { .. }
                    | ThreadEvent::Usage(_)
                    | ThreadEvent::Plan { .. }
                    | ThreadEvent::ThreadModelReported { .. }
                    | ThreadEvent::ReasoningLevelReported { .. }
            )
        });
        if !events.is_empty() {
            for event in &events {
                match event {
                    ThreadEvent::ToolCall(call) if call.status == ToolStatus::Background => {
                        self.background.keep_tools(vec![call.id.clone()]);
                    }
                    ThreadEvent::ToolCallUpdate(update)
                        if update.status == Some(ToolStatus::Background) =>
                    {
                        self.background.keep_tools(vec![update.id.clone()]);
                    }
                    _ => {}
                }
                self.background.observe(event);
            }
            self.log.record_batch(events).await?;
        }
        Ok(true)
    }
}
