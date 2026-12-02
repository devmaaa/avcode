//! The reported model used in the next turn context.

use avcode_events::{EngineEvent, ModelChoice, ThreadEvent, ThreadLogEntry};

use super::ThreadLogRecorder;
use crate::thread_log::LogError;

impl ThreadLogRecorder {
    /// The last model choice in the log, which the next turn runs with.
    pub(crate) fn model_choice(&self) -> &ModelChoice {
        &self.model_choice
    }

    /// Records a different model choice. The same choice again writes nothing.
    pub(crate) async fn choose_model(&mut self, choice: ModelChoice) -> Result<(), LogError> {
        if choice != self.model_choice {
            self.record(ThreadEvent::ModelChoiceChanged {
                choice: choice.clone(),
            })
            .await?;
            self.model_choice = choice;
        }
        if let Some(request) = self.request {
            self.publish(EngineEvent::ModelChoiceAccepted {
                thread: self.id.clone(),
                request,
            })
            .await;
        }
        Ok(())
    }
}

pub(super) fn last_reported_model<'a>(
    mut newest: impl Iterator<Item = &'a ThreadLogEntry>,
) -> Option<Option<String>> {
    newest.find_map(|entry| match &entry.event {
        ThreadEvent::ThreadModelReported { model } => {
            Some((!model.is_empty()).then(|| model.clone()))
        }
        ThreadEvent::HarnessSessionReset | ThreadEvent::ModelChoiceChanged { .. } => Some(None),
        _ => None,
    })
}
