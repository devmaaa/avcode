//! The harness shelf's model list as data: which rows a catalogue gives for
//! a filter, which one is chosen, how each is tagged, and what the Pinned
//! tab gathers from every harness.

use std::collections::BTreeSet;

use avcode_events::{CatalogueModel, HarnessCatalogue};

use super::harness_tab::HarnessTab;

/// The person's pinned models: a tab's key and a model id.
pub(crate) type Pins = BTreeSet<(String, String)>;

/// One model as the shelf lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ModelRow {
    pub(crate) tab: HarnessTab,
    pub(crate) id: String,
    pub(crate) label: String,
    /// The harness's own short description, with the default marked.
    pub(crate) tag: Option<String>,
    pub(crate) default: bool,
    pub(crate) chosen: bool,
    pub(crate) pinned: bool,
    /// Whether choosing it can take effect here.
    pub(crate) enabled: bool,
}

/// One harness's catalogue as a source of rows.
#[derive(Clone, Copy)]
pub(crate) struct Source<'a> {
    pub(crate) tab: HarnessTab,
    pub(crate) catalogue: &'a HarnessCatalogue,
    pub(crate) enabled: bool,
}

/// The model the shelf checks: the person's choice, else the one the
/// harness reported in use when it lists it, else the harness's default.
pub(crate) fn chosen<'a>(
    catalogue: &'a HarnessCatalogue,
    choice: Option<&'a str>,
    reported: Option<&'a str>,
) -> Option<&'a str> {
    choice
        .or_else(|| reported.filter(|id| catalogue.model(id).is_some()))
        .or(catalogue.default_model.as_deref())
}

/// Whether a model's name or id holds what the person typed, ignoring case
/// and the spaces around it.
pub(crate) fn matches(filter: &str, label: &str, id: &str) -> bool {
    let wanted = filter.trim().to_lowercase();
    wanted.is_empty()
        || label.to_lowercase().contains(&wanted)
        || id.to_lowercase().contains(&wanted)
}

/// A harness tab's rows, in the harness's own order.
pub(crate) fn rows(
    source: Source<'_>,
    chosen: Option<&str>,
    pins: &Pins,
    filter: &str,
) -> Vec<ModelRow> {
    source
        .catalogue
        .models
        .iter()
        .filter(|model| matches(filter, &label(model), &model.id))
        .map(|model| row(source, model, chosen, pins))
        .collect()
}

/// The Pinned tab: every pinned model a catalogue still lists, harness by
/// harness in the tabs' order. A pin whose model is gone stays saved and
/// shows again once its harness lists it.
pub(crate) fn pinned(
    sources: &[Source<'_>],
    chosen: Option<(HarnessTab, &str)>,
    pins: &Pins,
    filter: &str,
) -> Vec<ModelRow> {
    sources
        .iter()
        .flat_map(|source| {
            let chosen = chosen
                .filter(|(tab, _)| *tab == source.tab)
                .map(|(_, id)| id);
            rows(*source, chosen, pins, filter)
                .into_iter()
                .filter(|row| row.pinned)
        })
        .collect()
}

/// Whether a model is pinned on a tab.
pub(crate) fn is_pinned(pins: &Pins, tab: HarnessTab, id: &str) -> bool {
    pins.contains(&(tab.key().to_owned(), id.to_owned()))
}

/// The name to show: the harness's label, or the id it takes back.
pub(crate) fn label(model: &CatalogueModel) -> String {
    let label = model.label.trim();
    if label.is_empty() {
        model.id.clone()
    } else {
        label.to_owned()
    }
}

fn row(source: Source<'_>, model: &CatalogueModel, chosen: Option<&str>, pins: &Pins) -> ModelRow {
    let label = label(model);
    let default = source.catalogue.default_model.as_deref() == Some(model.id.as_str());
    ModelRow {
        tab: source.tab,
        id: model.id.clone(),
        tag: tag(&label, model.description.as_deref(), default),
        label,
        default,
        chosen: chosen == Some(model.id.as_str()),
        pinned: is_pinned(pins, source.tab, &model.id),
        enabled: source.enabled,
    }
}

/// The longest description a row shows as its tag. A tag is a word or two
/// beside the name; a harness's sentence would crowd the row and be cut.
const TAG_CHARS: usize = 24;

/// The harness's description when it is short enough to be a tag, after
/// "Default" on the harness's default model unless its name already says so.
fn tag(label: &str, description: Option<&str>, default: bool) -> Option<String> {
    let description = description
        .map(str::trim)
        .filter(|text| !text.is_empty() && text.chars().count() <= TAG_CHARS);
    let marked = default && !label.to_lowercase().contains("default");
    match (marked, description) {
        (true, Some(text)) => Some(format!("Default · {text}")),
        (true, None) => Some("Default".into()),
        (false, text) => text.map(str::to_owned),
    }
}

#[cfg(test)]
mod tests {
    use avcode_events::{CatalogueKey, CatalogueModel, HarnessCatalogue};

    use super::{HarnessTab, Pins, Source, chosen, matches, pinned, rows, tag};

    fn model(id: &str, label: &str, description: Option<&str>) -> CatalogueModel {
        CatalogueModel {
            id: id.into(),
            label: label.into(),
            description: description.map(str::to_owned),
            reasoning_levels: None,
            default_reasoning_level: None,
        }
    }

    fn catalogue(key: CatalogueKey, models: Vec<CatalogueModel>) -> HarnessCatalogue {
        HarnessCatalogue {
            default_model: models.get(1).map(|model| model.id.clone()),
            models,
            ..HarnessCatalogue::empty(key)
        }
    }

    fn demo() -> HarnessCatalogue {
        catalogue(
            CatalogueKey::Scripted,
            vec![
                model("deep", "Deep", Some("Long work")),
                model("balanced", "Balanced", Some("Everyday")),
                model("quick", "", None),
            ],
        )
    }

    fn pins(items: &[(&str, &str)]) -> Pins {
        items
            .iter()
            .map(|(tab, id)| ((*tab).to_owned(), (*id).to_owned()))
            .collect()
    }

    #[test]
    fn the_filter_narrows_by_name_or_id_ignoring_case() {
        let cases = [
            ("", true),
            ("  ", true),
            ("deep", true),
            (" DEE ", true),
            ("prep", true),
            ("quick", false),
        ];
        for (filter, expected) in cases {
            assert_eq!(
                matches(filter, "Deep", "prepared-deep"),
                expected,
                "{filter}"
            );
        }
        let source = Source {
            tab: HarnessTab::Demos,
            catalogue: &demo(),
            enabled: true,
        };
        let ids = |filter| {
            rows(source, None, &Pins::new(), filter)
                .into_iter()
                .map(|row| row.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(""), ["deep", "balanced", "quick"]);
        assert_eq!(ids("a"), ["balanced"]);
        assert_eq!(ids("zzz"), Vec::<String>::new());
    }

    #[test]
    fn rows_carry_the_description_the_default_the_choice_and_the_pin() {
        let catalogue = demo();
        let source = Source {
            tab: HarnessTab::Demos,
            catalogue: &catalogue,
            enabled: true,
        };
        let listed = rows(
            source,
            Some("quick"),
            &pins(&[("demos", "deep"), ("codex", "balanced")]),
            "",
        );
        let summary: Vec<_> = listed
            .iter()
            .map(|row| {
                (
                    row.label.as_str(),
                    row.tag.as_deref(),
                    row.default,
                    row.chosen,
                    row.pinned,
                )
            })
            .collect();
        assert_eq!(
            summary,
            [
                ("Deep", Some("Long work"), false, false, true),
                ("Balanced", Some("Default · Everyday"), true, false, false),
                ("quick", None, false, true, false),
            ]
        );
    }

    #[test]
    fn the_default_is_marked_once() {
        let cases = [
            (
                "Balanced",
                Some("Everyday"),
                true,
                Some("Default · Everyday"),
            ),
            ("Balanced", None, true, Some("Default")),
            ("Default (recommended)", Some("Opus"), true, Some("Opus")),
            ("Deep", Some("  "), false, None),
            ("Deep", Some(" Long "), false, Some("Long")),
            (
                "Deep",
                Some("A whole sentence about what this model is good at"),
                false,
                None,
            ),
            (
                "Balanced",
                Some("A whole sentence about what this model is good at"),
                true,
                Some("Default"),
            ),
        ];
        for (label, description, default, expected) in cases {
            assert_eq!(tag(label, description, default).as_deref(), expected);
        }
    }

    #[test]
    fn the_checked_model_is_the_choice_then_the_reported_then_the_default() {
        let catalogue = demo();
        let cases = [
            (Some("deep"), Some("quick"), Some("deep")),
            (None, Some("quick"), Some("quick")),
            (None, Some("unlisted"), Some("balanced")),
            (None, None, Some("balanced")),
            (Some("unlisted"), None, Some("unlisted")),
        ];
        for (choice, reported, expected) in cases {
            assert_eq!(chosen(&catalogue, choice, reported), expected);
        }
        let empty = HarnessCatalogue::empty(CatalogueKey::Scripted);
        assert_eq!(chosen(&empty, None, Some("x")), None);
    }

    #[test]
    fn pinned_gathers_every_harness_and_drops_what_no_catalogue_lists() {
        let demo = demo();
        let codex = catalogue(
            CatalogueKey::Unknown,
            vec![model("gpt", "GPT", None), model("mini", "Mini", None)],
        );
        let sources = [
            Source {
                tab: HarnessTab::Codex,
                catalogue: &codex,
                enabled: false,
            },
            Source {
                tab: HarnessTab::Demos,
                catalogue: &demo,
                enabled: true,
            },
        ];
        let saved = pins(&[
            ("demos", "quick"),
            ("codex", "gpt"),
            ("codex", "gone"),
            ("claude", "deep"),
        ]);
        let listed = pinned(&sources, Some((HarnessTab::Demos, "quick")), &saved, "");
        let summary: Vec<_> = listed
            .iter()
            .map(|row| (row.tab, row.id.as_str(), row.chosen, row.enabled))
            .collect();
        assert_eq!(
            summary,
            [
                (HarnessTab::Codex, "gpt", false, false),
                (HarnessTab::Demos, "quick", true, true),
            ]
        );
        assert!(pinned(&sources, None, &Pins::new(), "").is_empty());
        assert_eq!(pinned(&sources, None, &saved, "GP").len(), 1);
    }
}
