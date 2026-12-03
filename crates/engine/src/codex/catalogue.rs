//! Reads Codex's models from `model/list`. Each model names its id, display
//! name, description, the reasoning efforts it accepts with their
//! descriptions, its default effort and whether it is the default. Models
//! Codex hides from its own picker are left out.

use avcode_events::{CatalogueKey, CatalogueModel, HarnessCatalogue, ReasoningLevel};
use serde_json::Value;

use crate::catalogue::level_label;

/// How many pages avcode reads before keeping what it has.
pub(super) const MAX_PAGES: usize = 8;

/// The catalogue in the `data` of every page read, when it lists any models.
pub(super) fn from_pages(pages: &[Value]) -> Option<HarnessCatalogue> {
    let mut catalogue = HarnessCatalogue::empty(CatalogueKey::Unknown);
    let entries = pages
        .iter()
        .flat_map(|page| page["data"].as_array().into_iter().flatten());
    for entry in entries.filter(|entry| entry["hidden"] != true) {
        let Some(id) = entry["id"].as_str() else {
            continue;
        };
        let efforts = entry["supportedReasoningEfforts"].as_array();
        let mut levels = Vec::new();
        for effort in efforts.into_iter().flatten() {
            let Some(level) = effort["reasoningEffort"].as_str() else {
                continue;
            };
            levels.push(level.to_owned());
            if !catalogue
                .reasoning_levels
                .iter()
                .any(|known| known.id == level)
            {
                catalogue.reasoning_levels.push(ReasoningLevel {
                    id: level.to_owned(),
                    label: level_label(level),
                    description: effort["description"].as_str().map(str::to_owned),
                });
            }
        }
        let default_level = entry["defaultReasoningEffort"].as_str().map(str::to_owned);
        if entry["isDefault"] == true && catalogue.default_model.is_none() {
            catalogue.default_model = Some(id.to_owned());
            catalogue.default_reasoning_level.clone_from(&default_level);
        }
        catalogue.models.push(CatalogueModel {
            id: id.to_owned(),
            label: entry["displayName"].as_str().unwrap_or(id).to_owned(),
            description: entry["description"].as_str().map(str::to_owned),
            reasoning_levels: Some(levels),
            default_reasoning_level: default_level,
        });
    }
    (!catalogue.models.is_empty()).then_some(catalogue)
}

/// The cursor of the next page, when the list goes on.
pub(super) fn next_cursor(page: &Value) -> Option<&str> {
    page["nextCursor"]
        .as_str()
        .filter(|cursor| !cursor.is_empty())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    // Built from the app-server v2 `Model` and `ModelListResponse` schemas;
    // confirm against a recorded `model/list` reply at the first real run.
    fn page(models: &Value, cursor: Option<&str>) -> Value {
        json!({ "data": models, "nextCursor": cursor })
    }

    #[test]
    fn reads_models_efforts_and_defaults_across_pages() {
        let first = page(
            &json!([
                {"id": "large", "model": "large", "displayName": "Large", "description": "Deep work",
                 "hidden": false, "isDefault": true, "defaultReasoningEffort": "medium",
                 "supportedReasoningEfforts": [
                     {"reasoningEffort": "low", "description": "Quick"},
                     {"reasoningEffort": "medium", "description": "Balanced"},
                     {"reasoningEffort": "high", "description": "Thorough"}
                 ], "inputModalities": ["text"], "serviceTiers": []},
                {"id": "internal", "displayName": "Internal", "hidden": true, "isDefault": false,
                 "supportedReasoningEfforts": [], "defaultReasoningEffort": "low"}
            ]),
            Some("next"),
        );
        let second = page(
            &json!([
                {"id": "mini", "displayName": "Mini", "description": "", "hidden": false,
                 "isDefault": false, "defaultReasoningEffort": "low",
                 "supportedReasoningEfforts": [{"reasoningEffort": "low", "description": "Quick"},
                                               {"reasoningEffort": "minimal", "description": "Fastest"}]}
            ]),
            None,
        );
        assert_eq!(next_cursor(&first), Some("next"));
        assert_eq!(next_cursor(&second), None);
        let catalogue = from_pages(&[first, second]).unwrap();
        let ids: Vec<_> = catalogue
            .models
            .iter()
            .map(|model| model.id.as_str())
            .collect();
        assert_eq!(ids, ["large", "mini"]);
        assert_eq!(catalogue.default_model.as_deref(), Some("large"));
        assert_eq!(catalogue.default_reasoning_level.as_deref(), Some("medium"));
        assert_eq!(
            catalogue.models[1].reasoning_levels,
            Some(vec!["low".into(), "minimal".into()])
        );
        assert_eq!(
            catalogue.models[1].default_reasoning_level.as_deref(),
            Some("low")
        );
        let levels: Vec<_> = catalogue
            .reasoning_levels
            .iter()
            .map(|level| (level.id.as_str(), level.description.as_deref()))
            .collect();
        assert_eq!(
            levels,
            [
                ("low", Some("Quick")),
                ("medium", Some("Balanced")),
                ("high", Some("Thorough")),
                ("minimal", Some("Fastest"))
            ]
        );
    }

    #[test]
    fn an_empty_or_unreadable_list_reports_nothing() {
        for pages in [
            vec![],
            vec![page(&json!([]), None)],
            vec![json!({"data": "models"})],
            vec![page(&json!([{"displayName": "No id"}]), None)],
        ] {
            assert_eq!(from_pages(&pages), None);
        }
    }
}
