//! What a thread's log says about its model choice: the person's choice,
//! whether a turn has begun since it, the reasoning level the harness
//! reported in use, and the harness's latest refusal of a chosen value.

use avcode_events::{ModelChoice, ModelChoiceRefusal, ThreadEvent};

/// A chosen value the harness did not take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) model: Option<String>,
    pub(crate) reasoning_level: Option<String>,
    pub(crate) reason: ModelChoiceRefusal,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ModelState {
    /// The person's choice, once the log recorded one.
    pub(crate) choice: Option<ModelChoice>,
    /// A turn began after the choice was recorded, so the harness was given it.
    pub(crate) offered: bool,
    pub(crate) reported_level: Option<String>,
    /// Cleared by the next choice.
    pub(crate) refusal: Option<Refusal>,
}

impl ModelState {
    /// Applies an entry about the model choice; `None` for any other entry.
    pub(crate) fn apply(&mut self, event: &ThreadEvent) -> Option<()> {
        match event {
            ThreadEvent::ModelChoiceChanged { choice } => {
                self.choice = Some(choice.clone());
                self.offered = false;
                self.refusal = None;
            }
            ThreadEvent::ReasoningLevelReported { level } => {
                self.reported_level = Some(level.clone()).filter(|level| !level.is_empty());
            }
            ThreadEvent::ReasoningLevelCleared => self.reported_level = None,
            ThreadEvent::ModelChoiceRefused {
                model,
                reasoning_level,
                reason,
            } => {
                self.refusal = Some(Refusal {
                    model: model.clone(),
                    reasoning_level: reasoning_level.clone(),
                    reason: *reason,
                });
            }
            _ => return None,
        }
        Some(())
    }

    /// A turn opened: a recorded choice has now been handed to the harness.
    pub(crate) fn turn_opened(&mut self) {
        self.offered = self.choice.is_some();
    }
}

#[cfg(test)]
mod tests {
    use avcode_events::{ModelChoice, ModelChoiceRefusal, ThreadEvent};

    use super::{ModelState, Refusal};

    #[test]
    fn a_new_choice_clears_the_last_refusal_until_a_turn_offers_it() {
        let mut state = ModelState::default();
        let choice = ModelChoice {
            model: Some("deep".into()),
            reasoning_level: Some("max".into()),
        };
        state.turn_opened();
        assert!(!state.offered);
        state.apply(&ThreadEvent::ModelChoiceChanged {
            choice: choice.clone(),
        });
        state.turn_opened();
        assert!(state.offered);
        state.apply(&ThreadEvent::ModelChoiceRefused {
            model: None,
            reasoning_level: Some("max".into()),
            reason: ModelChoiceRefusal::Refused,
        });
        state.apply(&ThreadEvent::ReasoningLevelReported {
            level: "high".into(),
        });
        assert_eq!(
            state.refusal,
            Some(Refusal {
                model: None,
                reasoning_level: Some("max".into()),
                reason: ModelChoiceRefusal::Refused,
            })
        );
        assert_eq!(state.reported_level.as_deref(), Some("high"));
        state.apply(&ThreadEvent::ModelChoiceChanged { choice });
        assert_eq!(state.refusal, None);
        assert!(!state.offered);
        assert_eq!(state.apply(&ThreadEvent::SubtreeStopRequested), None);
    }
}
