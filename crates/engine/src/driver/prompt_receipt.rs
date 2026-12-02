//! Keeps prompt-write intent and harness receipt distinct at the driver boundary.

use super::{DriverError, Turn, TurnOutput, WakeId, oneshot};

impl Turn {
    /// The harness acknowledged this prompt as its input. A wake can be
    /// marked delivered only on this evidence.
    pub fn acknowledge_prompt(&self) {
        if self.wake_receipt {
            let _ = self.output.send(TurnOutput::PromptAccepted);
        } else if self.reply_receipt {
            let _ = self.output.send(TurnOutput::AsyncAnswerReceived);
        }
    }

    /// Saves the possibility of delivery before the first byte can be written.
    pub(crate) async fn may_write_prompt(&self) -> Result<(), DriverError> {
        if !self.wake_receipt {
            return Ok(());
        }
        let (saved, confirmation) = oneshot::channel();
        let _ = self.output.send(TurnOutput::PromptDispatched(saved));
        if confirmation.await == Ok(true) {
            Ok(())
        } else {
            Err(DriverError::new(
                "avcode could not save the wake before sending it",
            ))
        }
    }

    /// Reports proof that the harness could not have decoded this prompt.
    pub(crate) fn prompt_not_written(&self) {
        self.prompt_not_taken_up();
    }

    /// Reports proof that the harness did not take up a dispatched prompt.
    pub(crate) fn prompt_not_taken_up(&self) {
        if self.wake_receipt || self.reply_receipt {
            let _ = self.output.send(TurnOutput::PromptNotTakenUp);
        }
    }

    /// Historical receipts never trigger more work in the harness.
    pub(crate) async fn wake_receipt_candidates(&self) -> Vec<WakeId> {
        if self.wake_receipt || self.reply_receipt {
            return Vec::new();
        }
        let (done, receipt) = oneshot::channel();
        let _ = self.output.send(TurnOutput::WakeReceiptCandidates(done));
        receipt.await.unwrap_or_default()
    }

    pub(crate) fn report_wake_receipts(&self, ids: Vec<WakeId>) {
        if !ids.is_empty() {
            let _ = self.output.send(TurnOutput::ConfirmedWakeReceipts(ids));
        }
    }
}

#[cfg(test)]
#[test]
fn a_proven_unwritten_question_answer_reports_that_outcome() {
    let (output, mut events) = tokio::sync::mpsc::unbounded_channel();
    let (_cancel, cancellation) = tokio::sync::watch::channel(false);
    let (_mode, permission_mode) = tokio::sync::watch::channel(avcode_events::PermissionMode::Ask);
    let turn = Turn::new(output, cancellation, permission_mode).with_reply_receipt(true);
    turn.prompt_not_written();
    assert!(matches!(
        events.try_recv(),
        Ok(TurnOutput::PromptNotTakenUp)
    ));
}
