//! The harness shelf's Pip Meter as data: which reasoning levels a model
//! takes, lowest first, which one is chosen, and the word to show when a
//! harness reported none or the model takes none.

use avcode_events::{HarnessCatalogue, ReasoningLevel};

/// What the reasoning column shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Meter {
    /// The harness reported no levels: it chooses.
    HarnessDefault,
    /// The model takes no reasoning level.
    NoLevels,
    /// One row per level the model takes, lowest first.
    Levels(Vec<LevelRow>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LevelRow {
    pub(crate) id: String,
    pub(crate) label: String,
    /// The level's place among all of the harness's levels (zero-based) and
    /// their count, so a pip means the same step for every model.
    pub(crate) step: usize,
    pub(crate) steps: usize,
    pub(crate) chosen: bool,
    pub(crate) default: bool,
}

/// The column for `model` when the person wants `wanted`.
pub(crate) fn meter(
    catalogue: Option<&HarnessCatalogue>,
    model: Option<&str>,
    wanted: Option<&str>,
) -> Meter {
    let Some(catalogue) = catalogue.filter(|catalogue| !catalogue.reasoning_levels.is_empty())
    else {
        return Meter::HarnessDefault;
    };
    let levels = catalogue.levels_for(model);
    if levels.is_empty() {
        return Meter::NoLevels;
    }
    let chosen = level_for(catalogue, model, wanted);
    let default = level_for(catalogue, model, None);
    let steps = catalogue.reasoning_levels.len();
    Meter::Levels(
        levels
            .into_iter()
            .map(|level| LevelRow {
                id: level.id.clone(),
                label: word(level),
                step: catalogue
                    .reasoning_levels
                    .iter()
                    .position(|each| each.id == level.id)
                    .unwrap_or(0),
                steps,
                chosen: chosen == Some(level.id.as_str()),
                default: default == Some(level.id.as_str()),
            })
            .collect(),
    )
}

/// The level `model` runs at when the person wants `wanted`: that level
/// when the model takes it, otherwise the model's default when it takes
/// that, otherwise none.
pub(crate) fn level_for<'a>(
    catalogue: &'a HarnessCatalogue,
    model: Option<&str>,
    wanted: Option<&'a str>,
) -> Option<&'a str> {
    let levels = catalogue.levels_for(model);
    let takes = |id: &str| levels.iter().any(|level| level.id == id);
    wanted
        .filter(|id| takes(id))
        .or_else(|| catalogue.default_level_for(model).filter(|id| takes(id)))
}

/// The word beside the meter: the harness's label, or its id in capitals.
pub(crate) fn word(level: &ReasoningLevel) -> String {
    let label = level.label.trim();
    if label.is_empty() {
        crate::composer::reasoning_word(&level.id).unwrap_or_default()
    } else {
        label.to_owned()
    }
}

/// The level one step from `current` in `meter`, for the keyboard.
pub(crate) fn beside(meter: &Meter, higher: bool) -> Option<&LevelRow> {
    let Meter::Levels(rows) = meter else {
        return None;
    };
    let current = rows.iter().position(|row| row.chosen);
    let index = match (current, higher) {
        (None, true) => 0,
        (None, false) => rows.len().checked_sub(1)?,
        (Some(index), true) => (index + 1).min(rows.len() - 1),
        (Some(index), false) => index.saturating_sub(1),
    };
    rows.get(index)
}

#[cfg(test)]
mod tests {
    use avcode_events::{CatalogueKey, CatalogueModel, HarnessCatalogue, ReasoningLevel};

    use super::{Meter, beside, level_for, meter};

    fn demo() -> HarnessCatalogue {
        let level = |id: &str, label: &str| ReasoningLevel {
            id: id.into(),
            label: label.into(),
            description: None,
        };
        let model = |id: &str, levels: Option<Vec<&str>>, default: Option<&str>| CatalogueModel {
            id: id.into(),
            label: id.into(),
            description: None,
            reasoning_levels: levels.map(|ids| ids.into_iter().map(str::to_owned).collect()),
            default_reasoning_level: default.map(str::to_owned),
        };
        HarnessCatalogue {
            models: vec![
                model("deep", None, Some("high")),
                model("balanced", None, None),
                model("quick", Some(vec!["low", "medium"]), Some("low")),
                model("plain", Some(vec![]), None),
            ],
            default_model: Some("balanced".into()),
            reasoning_levels: vec![
                level("low", "Low"),
                level("medium", "Medium"),
                level("high", "High"),
                level("xhigh", ""),
            ],
            default_reasoning_level: Some("medium".into()),
            ..HarnessCatalogue::empty(CatalogueKey::Scripted)
        }
    }

    fn shown(meter: &Meter) -> Vec<(String, usize, bool, bool)> {
        match meter {
            Meter::Levels(rows) => rows
                .iter()
                .map(|row| (row.label.clone(), row.step, row.chosen, row.default))
                .collect(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn the_meter_shows_what_the_model_takes_lowest_first() {
        let catalogue = demo();
        let all = meter(Some(&catalogue), Some("deep"), Some("xhigh"));
        assert_eq!(
            shown(&all),
            [
                ("Low".into(), 0, false, false),
                ("Medium".into(), 1, false, false),
                ("High".into(), 2, false, true),
                ("Xhigh".into(), 3, true, false),
            ]
        );
        let fewer = meter(Some(&catalogue), Some("quick"), Some("high"));
        assert_eq!(
            shown(&fewer),
            [
                ("Low".into(), 0, true, true),
                ("Medium".into(), 1, false, false)
            ]
        );
        if let Meter::Levels(rows) = &fewer {
            assert!(rows.iter().all(|row| row.steps == 4));
        }
    }

    #[test]
    fn the_meter_says_when_there_is_nothing_to_choose() {
        let catalogue = demo();
        let cases = [
            (None, Some("deep"), Meter::HarnessDefault),
            (
                Some(HarnessCatalogue::empty(CatalogueKey::Scripted)),
                None,
                Meter::HarnessDefault,
            ),
            (Some(catalogue), Some("plain"), Meter::NoLevels),
        ];
        for (catalogue, model, expected) in cases {
            assert_eq!(meter(catalogue.as_ref(), model, None), expected);
        }
    }

    #[test]
    fn a_level_the_model_does_not_take_falls_back_to_its_default() {
        let catalogue = demo();
        let cases = [
            (Some("quick"), Some("medium"), Some("medium")),
            (Some("quick"), Some("high"), Some("low")),
            (Some("quick"), None, Some("low")),
            (Some("balanced"), None, Some("medium")),
            (None, Some("xhigh"), Some("xhigh")),
            (Some("plain"), Some("low"), None),
            (Some("unlisted"), Some("bogus"), Some("medium")),
        ];
        for (model, wanted, expected) in cases {
            assert_eq!(
                level_for(&catalogue, model, wanted),
                expected,
                "{model:?} {wanted:?}"
            );
        }
    }

    #[test]
    fn the_keyboard_steps_within_the_model_s_levels() {
        let catalogue = demo();
        let quick = meter(Some(&catalogue), Some("quick"), Some("low"));
        assert_eq!(
            beside(&quick, true).map(|row| row.id.as_str()),
            Some("medium")
        );
        let top = meter(Some(&catalogue), Some("quick"), Some("medium"));
        assert_eq!(
            beside(&top, true).map(|row| row.id.as_str()),
            Some("medium")
        );
        assert_eq!(
            beside(&quick, false).map(|row| row.id.as_str()),
            Some("low")
        );
        assert_eq!(beside(&Meter::NoLevels, true), None);
    }
}
