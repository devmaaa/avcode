//! The model and reasoning level of an ACP session, from its configuration
//! options: a select with category `model` and one with category
//! `thought_level`. A choice is passed with `session/set_config_option`, for
//! this session only. ACP names no default and does not say which levels each
//! model takes, so a fresh session's current values stand for the defaults.

use avcode_events::{
    CatalogueKey, CatalogueModel, HarnessCatalogue, ModelChoice, ModelChoiceRefusal,
    ReasoningLevel, ThreadEvent,
};
use serde_json::{Value, json};

use super::connection::{Connection, Inbox};
use super::error::Error;

const SET: &str = "session/set_config_option";
const INVALID_PARAMS: i64 = -32602;

#[derive(Debug, Default)]
pub(super) struct Choices {
    model: Option<Select>,
    level: Option<Select>,
    /// The choice last sent to this session, accepted or not.
    attempted: ModelChoice,
    reported: ModelChoice,
    defaults: ModelChoice,
    legacy: Vec<String>,
    legacy_model: Option<Select>,
    attempted_level: Option<LevelAttempt>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Select {
    id: String,
    current: Option<String>,
    values: Vec<Value>,
}

#[derive(Debug, PartialEq, Eq)]
struct LevelAttempt {
    model: Option<String>,
    offer: Option<Select>,
    value: String,
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Model,
    Level,
}

impl Choices {
    #[cfg(test)]
    fn parse(result: &Value) -> Self {
        let mut choices = Self::restored(result);
        choices.capture_defaults();
        choices
    }

    pub(super) fn capture_defaults(&mut self) {
        self.defaults = ModelChoice {
            model: self
                .configured(Kind::Model)
                .and_then(|model| model.current.clone()),
            reasoning_level: self.level.as_ref().and_then(|level| level.current.clone()),
        };
    }

    pub(super) fn restored(result: &Value) -> Self {
        let mut choices = Self::default();
        choices.update(result);
        choices
    }

    /// Reads a newer option list, keeping what was sent and reported.
    pub(super) fn update(&mut self, result: &Value) -> bool {
        let variants = result["models"]["availableModels"]
            .as_array()
            .map(|models| {
                models
                    .iter()
                    .take(256)
                    .filter_map(|model| model["modelId"].as_str())
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            });
        let legacy_model = legacy_select(result);
        let mut legacy_changed = legacy_model.is_some() && legacy_model != self.legacy_model;
        if legacy_model.is_some() {
            self.legacy_model = legacy_model;
        }
        legacy_changed |= variants
            .as_ref()
            .is_some_and(|variants| *variants != self.legacy);
        if let Some(variants) = variants {
            self.legacy = variants;
        }
        if result["configOptions"].is_array() {
            let model = select(result, "model");
            let level = select(result, "thought_level");
            let changed = self.model != model || self.level != level;
            if changed {
                self.attempted_level = None;
            }
            self.model = model;
            self.level = level;
            changed || legacy_changed
        } else {
            legacy_changed
        }
    }

    /// The catalogue a fresh session offers, when it offers a model or level.
    pub(super) fn catalogue(&self) -> Option<HarnessCatalogue> {
        if self.configured(Kind::Model).is_none() && self.level.is_none() {
            return None;
        }
        let mut catalogue = HarnessCatalogue::empty(CatalogueKey::Unknown);
        if let Some(model) = self.configured(Kind::Model) {
            catalogue.models = model
                .values
                .iter()
                .filter_map(|value| {
                    Some(CatalogueModel {
                        id: value["value"].as_str()?.to_owned(),
                        label: value["name"].as_str().unwrap_or_default().to_owned(),
                        description: value["description"].as_str().map(str::to_owned),
                        reasoning_levels: None,
                        default_reasoning_level: None,
                    })
                })
                .collect();
            catalogue.default_model.clone_from(&self.defaults.model);
        }
        if let Some(level) = &self.level {
            catalogue.reasoning_levels = level
                .values
                .iter()
                .filter_map(|value| {
                    Some(ReasoningLevel {
                        id: value["value"].as_str()?.to_owned(),
                        label: value["name"].as_str().unwrap_or_default().to_owned(),
                        description: value["description"].as_str().map(str::to_owned),
                    })
                })
                .collect();
            if self
                .configured(Kind::Model)
                .and_then(|model| model.current.as_ref())
                == self.defaults.model.as_ref()
            {
                catalogue
                    .default_reasoning_level
                    .clone_from(&self.defaults.reasoning_level);
            }
        }
        self.associate_levels(&mut catalogue);
        Some(catalogue)
    }

    fn associate_levels(&self, catalogue: &mut HarnessCatalogue) {
        let Some(model) = &self.model else { return };
        let Some(current) = &model.current else {
            return;
        };
        let ids = catalogue
            .models
            .iter()
            .map(|model| model.id.clone())
            .collect::<Vec<_>>();
        let current_levels: Vec<_> = catalogue
            .reasoning_levels
            .iter()
            .map(|level| level.id.clone())
            .collect();
        for option in &mut catalogue.models {
            if option.id == *current {
                option.reasoning_levels = Some(current_levels.clone());
            } else {
                let supported = self.legacy_levels(&option.id, &ids);
                option.reasoning_levels = Some(supported.clone());
                for id in supported {
                    if !catalogue
                        .reasoning_levels
                        .iter()
                        .any(|level| level.id == id)
                    {
                        catalogue.reasoning_levels.push(ReasoningLevel {
                            label: id.clone(),
                            id,
                            description: None,
                        });
                    }
                }
            }
        }
    }

    fn legacy_levels(&self, model: &str, bases: &[String]) -> Vec<String> {
        ["low", "medium", "high", "xhigh", "max"]
            .into_iter()
            .filter(|level| {
                let variant = format!("{model}-{level}");
                self.legacy.contains(&variant) && !bases.contains(&variant)
            })
            .map(str::to_owned)
            .collect()
    }

    pub(super) fn publish(&self, reporter: Option<&crate::catalogue::Reporter>) {
        if let Some(reporter) = reporter
            && let Some(catalogue) = self.catalogue()
        {
            reporter.report(catalogue);
        }
    }

    /// Applies one choice against the latest offer and reports a refusal.
    pub(super) async fn apply(
        &mut self,
        connection: &mut Connection,
        inbox: &mut Inbox,
        session: &str,
        kind: Kind,
        choice: &ModelChoice,
    ) -> Result<Option<ThreadEvent>, Error> {
        let (chosen, attempted) = match kind {
            Kind::Model => (&choice.model, &mut self.attempted.model),
            Kind::Level => (&choice.reasoning_level, &mut self.attempted.reasoning_level),
        };
        if chosen == attempted && (matches!(kind, Kind::Model) || chosen.is_none()) {
            return Ok(None);
        }
        attempted.clone_from(chosen);
        let value = chosen.clone().or_else(|| self.default_for(kind));
        let outcome = match (kind, value) {
            (Kind::Level, Some(value)) => {
                let attempt = LevelAttempt {
                    model: self
                        .configured(Kind::Model)
                        .and_then(|model| model.current.clone()),
                    offer: self.level.clone(),
                    value,
                };
                if self.attempted_level.as_ref() == Some(&attempt) {
                    return Ok(None);
                }
                let outcome = self
                    .set(connection, inbox, session, kind, &attempt.value)
                    .await?;
                self.attempted_level = outcome.is_some().then_some(attempt);
                outcome
            }
            (Kind::Model, Some(value)) => {
                self.set(connection, inbox, session, kind, &value).await?
            }
            (_, None) => Some(ModelChoiceRefusal::Unsupported),
        };
        Ok(outcome.map(|reason| refused(kind, chosen.as_deref(), reason)))
    }

    fn default_for(&self, kind: Kind) -> Option<String> {
        match kind {
            Kind::Model => self
                .defaults
                .model
                .as_deref()
                .filter(|model| crate::catalogue::valid_id(model))
                .map(str::to_owned),
            Kind::Level
                if self
                    .configured(Kind::Model)
                    .and_then(|model| model.current.as_ref())
                    == self.defaults.model.as_ref() =>
            {
                self.defaults.reasoning_level.clone()
            }
            Kind::Level => None,
        }
    }

    fn configured(&self, kind: Kind) -> Option<&Select> {
        match kind {
            Kind::Model => self.model.as_ref().or(self.legacy_model.as_ref()),
            Kind::Level => self.level.as_ref(),
        }
    }

    async fn set(
        &mut self,
        connection: &mut Connection,
        inbox: &mut Inbox,
        session: &str,
        kind: Kind,
        value: &str,
    ) -> Result<Option<ModelChoiceRefusal>, Error> {
        let Some(option) = self.configured(kind) else {
            return Ok(Some(ModelChoiceRefusal::Unsupported));
        };
        if option.current.as_deref() == Some(value) {
            return Ok(None);
        }
        if matches!(kind, Kind::Model) && self.model.is_none() {
            if !option.values.iter().any(|option| option["value"] == value) {
                return Ok(Some(ModelChoiceRefusal::UnknownValue));
            }
            return self
                .set_legacy_model(connection, inbox, session, value)
                .await;
        }
        let params = json!({ "sessionId": session, "configId": option.id, "value": value });
        let mut update = None;
        let result = inbox
            .control_observing(connection, SET, params, |params| {
                if params["sessionId"] == session
                    && params["update"]["sessionUpdate"] == "config_option_update"
                {
                    update = Some(params["update"].clone());
                }
            })
            .await;
        match result {
            Ok(result) => {
                if let Some(update) = update {
                    self.update(&update);
                }
                self.update(&result);
                inbox.remember_configuration_reply(session, &result);
                let current = self
                    .configured(kind)
                    .and_then(|option| option.current.as_deref());
                Ok((current != Some(value)).then_some(ModelChoiceRefusal::Refused))
            }
            Err(Error::Rpc { code, .. }) => Ok(Some(if code == INVALID_PARAMS {
                ModelChoiceRefusal::UnknownValue
            } else {
                ModelChoiceRefusal::Refused
            })),
            Err(error) => Err(error),
        }
    }

    async fn set_legacy_model(
        &mut self,
        connection: &mut Connection,
        inbox: &mut Inbox,
        session: &str,
        value: &str,
    ) -> Result<Option<ModelChoiceRefusal>, Error> {
        let params = json!({ "sessionId": session, "modelId": value });
        match inbox.control(connection, "session/set_model", params).await {
            Ok(result) if result.is_object() => {
                if let Some(option) = &mut self.legacy_model {
                    option.current = Some(value.to_owned());
                }
                Ok(None)
            }
            Err(Error::Rpc {
                code: INVALID_PARAMS,
                ..
            }) => Ok(Some(ModelChoiceRefusal::UnknownValue)),
            Err(Error::Rpc { .. }) | Ok(_) => Ok(Some(ModelChoiceRefusal::Refused)),
            Err(error) => Err(error),
        }
    }

    /// The model and level the session reports in use, when they changed.
    pub(super) fn reports(&mut self) -> Vec<ThreadEvent> {
        let mut events = Vec::new();
        let model = self
            .configured(Kind::Model)
            .and_then(|option| option.current.clone());
        if model.is_some() && model != self.reported.model {
            self.reported.model.clone_from(&model);
            events.extend(model.map(|model| ThreadEvent::ThreadModelReported { model }));
        }
        let level = self
            .level
            .as_ref()
            .and_then(|option| option.current.clone());
        if level.is_some() && level != self.reported.reasoning_level {
            self.reported.reasoning_level.clone_from(&level);
            events.extend(level.map(|level| ThreadEvent::ReasoningLevelReported { level }));
        }
        events
    }
}

fn legacy_select(result: &Value) -> Option<Select> {
    let models = &result["models"];
    let values: Vec<_> = models["availableModels"]
        .as_array()?
        .iter()
        .take(256)
        .filter_map(|model| {
            let id = model["modelId"]
                .as_str()
                .filter(|id| crate::catalogue::valid_id(id))?;
            Some(json!({"value": id, "name": model["name"], "description": model["description"]}))
        })
        .collect();
    let current = models["currentModelId"]
        .as_str()
        .filter(|id| values.iter().any(|model| model["value"] == *id))
        .map(str::to_owned);
    (!values.is_empty()).then_some(Select {
        id: String::new(),
        current,
        values,
    })
}

fn select(result: &Value, category: &str) -> Option<Select> {
    let option = result["configOptions"].as_array()?.iter().find(|option| {
        option["type"] == "select"
            && option["category"] == category
            && option["id"].as_str().is_some_and(|id| !id.is_empty())
    })?;
    let values = option["options"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|item| match item["options"].as_array() {
            Some(group) => group.clone(),
            None => vec![item.clone()],
        })
        .filter(|item| item["value"].is_string())
        .collect();
    Some(Select {
        id: option["id"].as_str()?.to_owned(),
        current: option["currentValue"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 512)
            .map(str::to_owned),
        values,
    })
}

fn refused(kind: Kind, value: Option<&str>, reason: ModelChoiceRefusal) -> ThreadEvent {
    let value = value.map(str::to_owned);
    let (model, reasoning_level) = match kind {
        Kind::Model => (value, None),
        Kind::Level => (None, value),
    };
    ThreadEvent::ModelChoiceRefused {
        model,
        reasoning_level,
        reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Built from the ACP v1 `SessionConfigOption` schema; confirm against a
    // recorded Antigravity session at the first real run.
    fn options() -> Value {
        json!({"configOptions": [
            {"id": "mode", "name": "Mode", "category": "mode", "type": "select",
             "currentValue": "default", "options": [{"value": "default", "name": "Ask"}]},
            {"id": "model", "name": "Model", "category": "model", "type": "select",
             "currentValue": "fast",
             "options": [
                {"group": "main", "name": "Main", "options": [
                    {"value": "fast", "name": "Fast", "description": "Quick answers"},
                    {"value": "deep", "name": "Deep"}
                ]},
                {"value": 7, "name": "Broken"}
             ]},
            {"id": "effort", "name": "Thinking", "category": "thought_level", "type": "select",
             "currentValue": "medium",
             "options": [{"value": "low", "name": "Low"}, {"value": "medium", "name": "Medium"}]}
        ]})
    }

    #[test]
    fn a_fresh_session_offers_its_models_and_levels() {
        let catalogue = Choices::parse(&options()).catalogue().unwrap();
        let ids: Vec<_> = catalogue
            .models
            .iter()
            .map(|model| model.id.as_str())
            .collect();
        assert_eq!(ids, ["fast", "deep"]);
        assert_eq!(
            catalogue.models[0].description.as_deref(),
            Some("Quick answers")
        );
        assert_eq!(
            catalogue.models[0].reasoning_levels,
            Some(vec!["low".into(), "medium".into()])
        );
        assert_eq!(catalogue.default_model.as_deref(), Some("fast"));
        assert_eq!(catalogue.reasoning_levels.len(), 2);
        assert_eq!(catalogue.default_reasoning_level.as_deref(), Some("medium"));
    }

    #[test]
    fn a_session_without_these_options_offers_no_catalogue() {
        assert_eq!(Choices::parse(&json!({"sessionId": "s"})).catalogue(), None);
        let modes_only = json!({"configOptions": [{"id": "mode", "category": "mode",
            "type": "select", "currentValue": "default", "options": []}]});
        assert_eq!(Choices::parse(&modes_only).catalogue(), None);
    }

    #[test]
    fn the_current_values_are_reported_once() {
        let mut choices = Choices::parse(&options());
        assert_eq!(
            choices.reports(),
            [
                ThreadEvent::ThreadModelReported {
                    model: "fast".into()
                },
                ThreadEvent::ReasoningLevelReported {
                    level: "medium".into()
                },
            ]
        );
        assert!(choices.reports().is_empty());
    }
}

#[cfg(test)]
mod association_tests {
    use super::*;

    #[test]
    fn current_levels_stay_with_the_current_model_and_known_legacy_variants() {
        // Schema-built ACP options and Antigravity's concrete model variants.
        let choices = Choices::parse(&json!({"configOptions":[
            {"id":"model","category":"model","type":"select","currentValue":"fast",
                "options":[{"value":"fast"},{"value":"deep"},{"value":"plain"}]},
            {"id":"effort","category":"thought_level","type":"select","currentValue":"low",
                "options":[{"value":"low"}]}
        ],"models":{"availableModels":[{"modelId":"deep-medium"},{"modelId":"deep-high"}]}}));
        let catalogue = choices.catalogue().unwrap();
        let levels = |model| {
            catalogue
                .levels_for(Some(model))
                .into_iter()
                .map(|level| level.id.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(levels("fast"), ["low"]);
        assert_eq!(levels("deep"), ["medium", "high"]);
        assert!(levels("plain").is_empty());
    }
}

#[cfg(test)]
mod legacy_tests {
    use super::*;

    #[test]
    fn gap_legacy_offer_preserves_selectable_model_ids() {
        let choices = Choices::parse(&json!({"models":{
            "currentModelId":"deep-high",
            "availableModels":[{"modelId":"deep-high","name":"Deep High"},{"modelId":"fast","name":"Fast"}]
        }}));
        let catalogue = choices.catalogue().expect("legacy catalogue");
        assert_eq!(catalogue.default_model.as_deref(), Some("deep-high"));
        assert_eq!(catalogue.models[0].id, "deep-high");
        assert_eq!(catalogue.models[1].label, "Fast");
    }
}
