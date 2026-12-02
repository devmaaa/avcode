//! Settles an open turn and saves its assignment result with its ending.

use super::{RunningTurn, TurnExit};
use crate::delegation::channel::Notice;
use crate::thread_log::LogError;
use crate::thread_mode::unsupported;
use avcode_events::{EngineMessageSource, StopReason, ThreadEvent};

impl RunningTurn<'_> {
    pub(super) async fn finish(mut self, exit: TurnExit, retiring: bool) -> Result<(), LogError> {
        self.end_pending().await?;
        if retiring {
            std::mem::take(self.async_questions).end(self.log).await?;
        }
        if matches!(self.origin, Some(EngineMessageSource::AsyncQuestionAnswer))
            && let Some(text) = self.async_answer_receipt.notice()
        {
            self.log
                .record(ThreadEvent::EngineNotice { text: text.into() })
                .await?;
        }
        let (mut reason, detail, mut failure) = match exit {
            TurnExit::Returned(Ok(reason)) => (reason, None, None),
            TurnExit::Returned(Err(error)) => {
                (StopReason::Failed, Some(error.to_string()), error.failure)
            }
            TurnExit::UnsupportedMode => (
                StopReason::Failed,
                Some(unsupported(self.mode.effective())),
                None,
            ),
            TurnExit::StopOutputLimit => (
                StopReason::Cancelled,
                Some(
                    "avcode stopped the harness after its remaining output reached the limit. Its output is incomplete."
                        .into(),
                ),
                None,
            ),
            TurnExit::ForcedStop => {
                log::warn!(
                    "thread {}: the driver did not stop within {:?} of a cancel",
                    self.log.id,
                    self.cancel_grace,
                );
                (
                    StopReason::Cancelled,
                    Some("the driver did not stop in time and was stopped by the engine".into()),
                    None,
                )
            }
        };
        if self.stop_noted {
            reason = StopReason::Cancelled;
            failure = None;
        }
        self.log
            .record_batch(self.open_tools.settle(reason).collect())
            .await?;
        let end = self.log.next_seq();
        let stop_origin = self.mode.has_parent().then(|| self.stop.origin()).flatten();
        let event = ThreadEvent::TurnEnd {
            failure,
            stop_origin,
            reason,
            detail,
        };
        let result = self.excerpt.finish(reason, Some(end));
        let assignment = self
            .port
            .as_ref()
            .filter(|_| {
                matches!(
                    self.origin,
                    Some(EngineMessageSource::DelegatedAssignment { .. })
                )
            })
            .map(|port| avcode_storage::AssignmentResult {
                opening: port.origin.turn.0,
                result: result.clone(),
            });
        let entry = self
            .log
            .end(event, !retiring, self.stop.end_commit(), assignment)
            .await?;
        if retiring {
            self.log.publish_entry(entry).await;
        }
        if let Some(port) = self.port {
            let _ = port.sender.send(Notice::Ended(port.origin, result));
        }
        Ok(())
    }
}
