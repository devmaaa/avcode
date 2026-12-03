//! Records the translated events owned by the driver.

use super::output_queue::batchable;
use super::{EngineMessageSource, LogError, OutputQueue, RunningTurn, ThreadEvent};

impl RunningTurn<'_> {
    pub(super) async fn record_event(
        &mut self,
        event: ThreadEvent,
        queue: &mut OutputQueue,
    ) -> Result<(), LogError> {
        match event {
            ThreadEvent::UserMessage { .. }
            | ThreadEvent::EngineMessage { .. }
            | ThreadEvent::TurnContext { .. }
            | ThreadEvent::DelegationChanged { .. }
            | ThreadEvent::DelegationRequested(..)
            | ThreadEvent::DelegatedThreadLinked(..)
            | ThreadEvent::DelegationWakeChanged(..)
            | ThreadEvent::SubtreeStopRequested
            | ThreadEvent::TurnStopRequested
            | ThreadEvent::PermissionRequest { .. }
            | ThreadEvent::PermissionResolved { .. }
            | ThreadEvent::PermissionDeclinedAtLimit { .. }
            | ThreadEvent::QuestionRequested { .. }
            | ThreadEvent::QuestionResolved { .. }
            | ThreadEvent::PermissionModeChanged { .. }
            | ThreadEvent::PermissionModeWaiting { .. }
            | ThreadEvent::ModelChoiceChanged { .. }
            | ThreadEvent::TurnEnd { .. } => log::warn!(
                "thread {}: a driver tried to write a reserved thread event",
                self.log.id
            ),
            event if batchable(&event) && self.log.batches_output() => {
                let (batch, _reservations) = queue.ready_batch(event);
                for event in &batch {
                    self.capture(event);
                }
                self.log.record_batch(batch).await?;
            }
            event => {
                self.capture(&event);
                self.log.record(event).await?;
            }
        }
        Ok(())
    }

    fn capture(&mut self, event: &ThreadEvent) {
        self.open_tools.observe(event);
        self.background.observe(event);
        if matches!(
            self.origin,
            Some(EngineMessageSource::DelegatedAssignment { .. })
        ) {
            self.excerpt.observe(event);
        }
    }
}
