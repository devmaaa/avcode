//! The scripted driver's demo catalogue, and how the driver honours a model
//! choice the way a harness would: it reports what it runs on and refuses
//! what its catalogue does not list.

use avcode_events::{
    CatalogueKey, CatalogueModel, HarnessCatalogue, ModelChoice, ModelChoiceRefusal,
    ReasoningLevel, ThreadEvent,
};

/// Three prepared models, four levels and one model that accepts fewer.
/// They name no provider's models.
pub(crate) fn demo_catalogue() -> HarnessCatalogue {
    let model = |id: &str, label: &str, description: &str| CatalogueModel {
        id: id.into(),
        label: label.into(),
        description: Some(description.into()),
        reasoning_levels: None,
        default_reasoning_level: None,
    };
    let level = |id: &str, label: &str| ReasoningLevel {
        id: id.into(),
        label: label.into(),
        description: None,
    };
    HarnessCatalogue {
        key: CatalogueKey::Scripted,
        models: vec![
            CatalogueModel {
                default_reasoning_level: Some("high".into()),
                ..model("prepared-deep", "Deep", "Long, careful work")
            },
            model("prepared-balanced", "Balanced", "Everyday work"),
            CatalogueModel {
                reasoning_levels: Some(vec!["low".into(), "medium".into()]),
                default_reasoning_level: Some("low".into()),
                ..model("prepared-quick", "Quick", "Short answers")
            },
        ],
        default_model: Some("prepared-balanced".into()),
        reasoning_levels: vec![
            level("low", "Low"),
            level("medium", "Medium"),
            level("high", "High"),
            level("max", "Max"),
        ],
        default_reasoning_level: Some("medium".into()),
        harness_version: None,
        reported_at_ms: 0,
        installation: None,
        stale: false,
    }
}

/// What the driver reports at the start of a turn for a choice. A choice
/// left to the harness reports nothing, like a harness that does not say.
pub(super) fn honour(catalogue: &HarnessCatalogue, choice: &ModelChoice) -> Vec<ThreadEvent> {
    let mut events = Vec::new();
    if choice.is_harness_default() {
        return events;
    }
    let model = match choice.model.as_deref() {
        Some(id) if catalogue.model(id).is_some() => Some(id),
        Some(id) => {
            events.push(refused(Some(id), None, ModelChoiceRefusal::UnknownValue));
            catalogue.default_model.as_deref()
        }
        None => catalogue.default_model.as_deref(),
    };
    if choice.model.is_some()
        && let Some(model) = model
    {
        events.push(ThreadEvent::ThreadModelReported {
            model: model.into(),
        });
    }
    let accepted = catalogue.levels_for(model);
    let level = match choice.reasoning_level.as_deref() {
        Some(id) if accepted.iter().any(|level| level.id == id) => Some(id),
        Some(id) => {
            let known = catalogue
                .reasoning_levels
                .iter()
                .any(|level| level.id == id);
            let reason = if known {
                ModelChoiceRefusal::Refused
            } else {
                ModelChoiceRefusal::UnknownValue
            };
            events.push(refused(None, Some(id), reason));
            catalogue.default_level_for(model)
        }
        None => catalogue.default_level_for(model),
    };
    if let Some(level) = level {
        events.push(ThreadEvent::ReasoningLevelReported {
            level: level.into(),
        });
    }
    events
}

fn refused(model: Option<&str>, level: Option<&str>, reason: ModelChoiceRefusal) -> ThreadEvent {
    ThreadEvent::ModelChoiceRefused {
        model: model.map(str::to_owned),
        reasoning_level: level.map(str::to_owned),
        reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(model: Option<&str>, level: Option<&str>) -> ModelChoice {
        ModelChoice {
            model: model.map(str::to_owned),
            reasoning_level: level.map(str::to_owned),
        }
    }

    fn model(id: &str) -> ThreadEvent {
        ThreadEvent::ThreadModelReported { model: id.into() }
    }

    fn level(id: &str) -> ThreadEvent {
        ThreadEvent::ReasoningLevelReported { level: id.into() }
    }

    #[test]
    fn the_demo_catalogue_has_three_models_four_levels_and_one_narrower_model() {
        let catalogue = demo_catalogue();
        assert_eq!(catalogue.models.len(), 3);
        assert!(
            catalogue
                .models
                .iter()
                .all(|model| model.description.is_some())
        );
        assert_eq!(catalogue.reasoning_levels.len(), 4);
        assert_eq!(catalogue.levels_for(Some("prepared-quick")).len(), 2);
        assert!(
            catalogue
                .model(catalogue.default_model.as_deref().unwrap())
                .is_some()
        );
    }

    #[test]
    fn a_choice_is_reported_or_refused_like_a_harness_would() {
        let catalogue = demo_catalogue();
        for (chosen, expected) in [
            (choice(None, None), vec![]),
            (
                choice(Some("prepared-deep"), None),
                vec![model("prepared-deep"), level("high")],
            ),
            (
                choice(Some("prepared-deep"), Some("max")),
                vec![model("prepared-deep"), level("max")],
            ),
            (choice(None, Some("low")), vec![level("low")]),
            (
                choice(Some("prepared-quick"), Some("max")),
                vec![
                    model("prepared-quick"),
                    refused(None, Some("max"), ModelChoiceRefusal::Refused),
                    level("low"),
                ],
            ),
            (
                choice(Some("retired"), Some("ultra")),
                vec![
                    refused(Some("retired"), None, ModelChoiceRefusal::UnknownValue),
                    model("prepared-balanced"),
                    refused(None, Some("ultra"), ModelChoiceRefusal::UnknownValue),
                    level("medium"),
                ],
            ),
        ] {
            assert_eq!(honour(&catalogue, &chosen), expected, "{chosen:?}");
        }
    }

    #[test]
    fn an_empty_catalogue_refuses_every_value() {
        let empty = HarnessCatalogue::empty(CatalogueKey::Scripted);
        assert_eq!(
            honour(&empty, &choice(Some("any"), Some("high"))),
            [
                refused(Some("any"), None, ModelChoiceRefusal::UnknownValue),
                refused(None, Some("high"), ModelChoiceRefusal::UnknownValue),
            ]
        );
    }
}
