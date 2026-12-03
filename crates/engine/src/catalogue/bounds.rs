//! Bounds a catalogue a harness reported before the engine keeps it. A harness
//! can send anything: long text, control characters, repeated ids, defaults
//! that name nothing it lists.

use std::collections::HashSet;

use avcode_events::{CatalogueModel, HarnessCatalogue, ReasoningLevel};

use crate::delegation::policy::MODEL_ID_BYTES;

pub(crate) const MAX_MODELS: usize = 128;
const MAX_LEVELS: usize = 16;
const MAX_LABEL_CHARS: usize = 120;
const MAX_DESCRIPTION_CHARS: usize = 400;

/// Whether an id can be passed back to a harness: not blank, within the size
/// limit and free of control characters.
pub(crate) fn valid_id(id: &str) -> bool {
    !id.trim().is_empty() && id.len() <= MODEL_ID_BYTES && !id.chars().any(char::is_control)
}

/// A level's word when the harness gives only its id: `extra_high` reads
/// `Extra High`.
pub(crate) fn level_label(id: &str) -> String {
    id.split(['-', '_', ' '])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut letters = word.chars();
            letters.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(letters).collect()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn bound(catalogue: HarnessCatalogue) -> HarnessCatalogue {
    let reasoning_levels = levels(catalogue.reasoning_levels);
    let known: HashSet<&str> = reasoning_levels
        .iter()
        .map(|level| level.id.as_str())
        .collect();
    let level_in = |id: Option<String>| id.filter(|id| known.contains(id.as_str()));
    let models = models(catalogue.models, &known);
    let default_model = catalogue
        .default_model
        .filter(|id| models.iter().any(|model| model.id == *id));
    HarnessCatalogue {
        default_model,
        default_reasoning_level: level_in(catalogue.default_reasoning_level),
        models,
        reasoning_levels,
        ..catalogue
    }
}

fn levels(levels: Vec<ReasoningLevel>) -> Vec<ReasoningLevel> {
    let mut seen = HashSet::new();
    levels
        .into_iter()
        .filter(|level| valid_id(&level.id) && seen.insert(level.id.clone()))
        .take(MAX_LEVELS)
        .map(|level| ReasoningLevel {
            label: label(&level.label).unwrap_or_else(|| level_label(&level.id)),
            description: description(level.description),
            id: level.id,
        })
        .collect()
}

fn models(models: Vec<CatalogueModel>, levels: &HashSet<&str>) -> Vec<CatalogueModel> {
    let mut seen = HashSet::new();
    models
        .into_iter()
        .filter(|model| valid_id(&model.id) && seen.insert(model.id.clone()))
        .take(MAX_MODELS)
        .map(|model| {
            let accepted = model.reasoning_levels.map(|ids| {
                let mut seen = HashSet::new();
                ids.into_iter()
                    .filter(|id| levels.contains(id.as_str()) && seen.insert(id.clone()))
                    .collect::<Vec<_>>()
            });
            let default_reasoning_level = model.default_reasoning_level.filter(|id| {
                levels.contains(id.as_str()) && accepted.as_ref().is_none_or(|ids| ids.contains(id))
            });
            CatalogueModel {
                label: label(&model.label).unwrap_or_else(|| model.id.clone()),
                description: description(model.description),
                reasoning_levels: accepted,
                default_reasoning_level,
                id: model.id,
            }
        })
        .collect()
}

fn label(text: &str) -> Option<String> {
    clean(text, MAX_LABEL_CHARS)
}

fn description(text: Option<String>) -> Option<String> {
    text.and_then(|text| clean(&text, MAX_DESCRIPTION_CHARS))
}

fn clean(text: &str, limit: usize) -> Option<String> {
    let text: String = text
        .trim()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(limit)
        .collect();
    let text = text.trim_end();
    (!text.is_empty()).then(|| text.to_owned())
}
