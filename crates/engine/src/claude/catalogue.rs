//! Reads Claude Code's models from its `initialize` control reply. Each entry
//! names its value, display name, description and, when the model takes a
//! reasoning effort, the levels it accepts from lowest to highest. Claude
//! Code marks its default with the value `default` and names no default
//! effort.

use avcode_events::{CatalogueKey, CatalogueModel, HarnessCatalogue, ReasoningLevel};
use serde_json::Value;

use crate::catalogue::level_label;

const DEFAULT_MODEL: &str = "default";

/// The catalogue in an initialize reply, when it lists any models.
pub(super) fn from_initialize(reply: &Value) -> Option<HarnessCatalogue> {
    let entries = reply["models"].as_array()?;
    let mut catalogue = HarnessCatalogue::empty(CatalogueKey::Unknown);
    for entry in entries {
        let Some(id) = entry["value"].as_str() else {
            continue;
        };
        let levels: Vec<String> = if entry["supportsEffort"] == true {
            strings(&entry["supportedEffortLevels"])
        } else {
            Vec::new()
        };
        for level in &levels {
            if !catalogue
                .reasoning_levels
                .iter()
                .any(|known| known.id == *level)
            {
                catalogue.reasoning_levels.push(ReasoningLevel {
                    label: level_label(level),
                    id: level.clone(),
                    description: None,
                });
            }
        }
        catalogue.models.push(CatalogueModel {
            id: id.to_owned(),
            label: entry["displayName"].as_str().unwrap_or(id).to_owned(),
            description: entry["description"].as_str().map(str::to_owned),
            reasoning_levels: Some(levels),
            default_reasoning_level: None,
        });
    }
    if catalogue.models.is_empty() {
        return None;
    }
    catalogue.default_model = catalogue.model(DEFAULT_MODEL).map(|model| model.id.clone());
    Some(catalogue)
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item.as_str().map(str::to_owned))
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_models_levels_and_the_default_from_an_initialize_reply() {
        let reply = json!({
            "commands": [],
            "models": [
                {"value": "default", "displayName": "Default (recommended)",
                 "description": "Best for everyday tasks", "supportsEffort": true,
                 "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
                 "supportsFastMode": true},
                {"value": "older", "displayName": "Older", "description": "Fastest",
                 "supportsThinkingOff": true},
                {"value": "narrow", "supportsEffort": true, "supportedEffortLevels": ["low", 7]},
                {"displayName": "No value"},
            ],
        });
        let catalogue = from_initialize(&reply).unwrap();
        let ids: Vec<_> = catalogue
            .models
            .iter()
            .map(|model| model.id.as_str())
            .collect();
        assert_eq!(ids, ["default", "older", "narrow"]);
        assert_eq!(catalogue.default_model.as_deref(), Some("default"));
        assert_eq!(catalogue.default_reasoning_level, None);
        assert_eq!(catalogue.models[0].label, "Default (recommended)");
        assert_eq!(
            catalogue.models[0].description.as_deref(),
            Some("Best for everyday tasks")
        );
        assert_eq!(catalogue.models[1].reasoning_levels, Some(Vec::new()));
        assert_eq!(catalogue.models[2].label, "narrow");
        assert_eq!(
            catalogue.models[2].reasoning_levels,
            Some(vec!["low".into()])
        );
        let levels: Vec<_> = catalogue
            .reasoning_levels
            .iter()
            .map(|level| (level.id.as_str(), level.label.as_str()))
            .collect();
        assert_eq!(
            levels,
            [
                ("low", "Low"),
                ("medium", "Medium"),
                ("high", "High"),
                ("xhigh", "Xhigh"),
                ("max", "Max")
            ]
        );
    }

    #[test]
    fn a_reply_without_models_reports_nothing() {
        for reply in [
            json!({"current_permission_mode": "default"}),
            json!({"models": "many"}),
            json!({"models": [{"displayName": "No value"}]}),
        ] {
            assert_eq!(from_initialize(&reply), None, "{reply}");
        }
    }
}
