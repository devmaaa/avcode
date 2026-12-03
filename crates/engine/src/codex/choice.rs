//! Passes a thread's model choice to Codex on `turn/start`, which takes a
//! model and an effort "for this turn and subsequent turns", and turns the
//! model and effort Codex reports into thread events.

use avcode_events::{HarnessCatalogue, ModelChoice, ModelChoiceRefusal, ThreadEvent};
use serde_json::Value;

/// What Codex last reported for the thread on this connection.
#[derive(Debug, Default)]
pub(super) struct Reported {
    model: Option<String>,
    effort: Option<String>,
}

impl Reported {
    /// Events for a report of the model and effort in use; only what changed.
    pub(super) fn observe(&mut self, model: &Value, effort: &Value) -> Vec<ThreadEvent> {
        let mut events = Vec::new();
        if let Some(model) = model.as_str().filter(|model| !model.is_empty())
            && self.model.as_deref() != Some(model)
        {
            self.model = Some(model.to_owned());
            events.push(ThreadEvent::ThreadModelReported {
                model: model.to_owned(),
            });
        }
        if let Some(effort) = effort.as_str().filter(|effort| !effort.is_empty())
            && self.effort.as_deref() != Some(effort)
        {
            self.effort = Some(effort.to_owned());
            events.push(ThreadEvent::ReasoningLevelReported {
                level: effort.to_owned(),
            });
        }
        events
    }
}

/// Tracks turn overrides because Codex can retain a value on subsequent turns.
#[derive(Default, Debug)]
pub(super) struct Applied {
    defaults: ModelChoice,
    sent: ModelChoice,
    catalogue: Option<HarnessCatalogue>,
}

impl Applied {
    pub(super) fn catalogue(&mut self, catalogue: Option<HarnessCatalogue>) {
        if catalogue.is_some() {
            self.catalogue = catalogue;
        }
    }

    pub(super) fn fresh(&mut self, result: &Value) {
        self.defaults = ModelChoice {
            model: result["model"]
                .as_str()
                .filter(|model| crate::catalogue::valid_id(model))
                .map(str::to_owned),
            reasoning_level: reported_string(&result["reasoningEffort"])
                .filter(|level| crate::catalogue::valid_id(level)),
        };
    }

    pub(super) fn prepare(&self, params: &mut Value, choice: &ModelChoice) -> Option<ThreadEvent> {
        add(params, choice);
        let model = restore(
            params,
            "model",
            &choice.model,
            &self.sent.model,
            &self.defaults.model,
        );
        let target_model = params["model"]
            .as_str()
            .or(self.sent.model.as_deref())
            .or(self.defaults.model.as_deref());
        let level_default = self.default_level(target_model);
        let level = restore(
            params,
            "effort",
            &choice.reasoning_level,
            &self.sent.reasoning_level,
            &level_default,
        );
        (model || level).then_some(ThreadEvent::ModelChoiceRefused {
            model: None,
            reasoning_level: None,
            reason: ModelChoiceRefusal::Unsupported,
        })
    }

    fn default_level(&self, target: Option<&str>) -> Option<String> {
        if target == self.defaults.model.as_deref() && self.defaults.reasoning_level.is_some() {
            return self.defaults.reasoning_level.clone();
        }
        self.catalogue
            .as_ref()?
            .model(target?)?
            .default_reasoning_level
            .clone()
    }

    pub(super) fn accepted(&mut self, params: &Value, choice: &ModelChoice) {
        if params["model"].is_string() {
            self.sent.model = choice.model.clone();
        }
        if params["effort"].is_string() {
            self.sent.reasoning_level = choice.reasoning_level.clone();
        }
    }
}

fn reported_string(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn restore(
    params: &mut Value,
    key: &str,
    chosen: &Option<String>,
    previous: &Option<String>,
    default: &Option<String>,
) -> bool {
    if chosen.is_some() || previous.is_none() {
        return false;
    }
    if let Some(value) = default {
        params[key] = Value::from(value.as_str());
        false
    } else {
        true
    }
}

/// Adds the chosen model and effort to `turn/start` parameters.
pub(super) fn add(params: &mut Value, choice: &ModelChoice) {
    if let Some(model) = &choice.model {
        params["model"] = Value::from(model.as_str());
    }
    if let Some(effort) = &choice.reasoning_level {
        params["effort"] = Value::from(effort.as_str());
    }
}

/// Removes the choice from refused `turn/start` parameters and returns the
/// refusal to record. `None` when the parameters carried no choice.
pub(super) fn withdraw(params: &mut Value, choice: &ModelChoice) -> Option<ThreadEvent> {
    let fields = params.as_object_mut()?;
    let model = choice.model.as_ref().and_then(|_| fields.remove("model"));
    let effort = choice
        .reasoning_level
        .as_ref()
        .and_then(|_| fields.remove("effort"));
    let (model, reasoning_level) = (
        model.as_ref().and_then(reported_string),
        effort.as_ref().and_then(reported_string),
    );
    (model.is_some() || reasoning_level.is_some()).then_some(ThreadEvent::ModelChoiceRefused {
        model,
        reasoning_level,
        reason: ModelChoiceRefusal::Refused,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_report_names_only_what_changed() {
        let mut reported = Reported::default();
        assert_eq!(
            reported.observe(&json!("large"), &json!("high")),
            [
                ThreadEvent::ThreadModelReported {
                    model: "large".into()
                },
                ThreadEvent::ReasoningLevelReported {
                    level: "high".into()
                },
            ]
        );
        assert!(reported.observe(&json!("large"), &json!("high")).is_empty());
        assert!(reported.observe(&json!(null), &json!("")).is_empty());
        assert_eq!(
            reported.observe(&json!("large"), &json!("low")),
            [ThreadEvent::ReasoningLevelReported {
                level: "low".into()
            }]
        );
    }

    #[test]
    fn a_refused_choice_is_withdrawn_from_the_request() {
        let choice = ModelChoice {
            model: Some("large".into()),
            reasoning_level: Some("ultra".into()),
        };
        let mut params = json!({"threadId": "t", "input": []});
        add(&mut params, &choice);
        assert_eq!(params["model"], "large");
        assert_eq!(params["effort"], "ultra");
        assert_eq!(
            withdraw(&mut params, &choice),
            Some(ThreadEvent::ModelChoiceRefused {
                model: Some("large".into()),
                reasoning_level: Some("ultra".into()),
                reason: ModelChoiceRefusal::Refused,
            })
        );
        assert_eq!(params, json!({"threadId": "t", "input": []}));
        assert_eq!(withdraw(&mut params, &choice), None);
        add(&mut params, &ModelChoice::default());
        assert_eq!(params, json!({"threadId": "t", "input": []}));
    }
}
