//! The design's harness catalogues and pins, so the harness shelf shows the
//! design's own models, tags and levels; only Claude's names a default, as
//! the design tags only Sonnet so. These are picture fixtures only:
//! the app itself knows only what a harness reports.

use avcode_events::{
    CatalogueKey, CatalogueModel, EngineEvent, Harness, HarnessCatalogue, ReasoningLevel,
};

use crate::preferences::Change;
use crate::snapshots::{Fixture, Result};

/// The open thread's model and level as the harness reports them.
pub(super) const MODEL: &str = "claude-sonnet-4-6";
pub(super) const LEVEL: &str = "high";

pub(super) fn apply(fixture: &mut Fixture) -> Result<()> {
    let catalogues = vec![
        catalogue(
            Harness::ClaudeCode,
            &[
                ("claude-opus-4-6", "Claude Opus 4.6", Some("Deepest")),
                (MODEL, "Claude Sonnet 4.6", None),
                ("claude-haiku-4-5", "Claude Haiku 4.5", Some("Fast")),
            ],
            Some(MODEL),
            &[
                ("low", "Low"),
                ("medium", "Medium"),
                ("high", "High"),
                ("max", "Max"),
            ],
        ),
        catalogue(
            Harness::Codex,
            &[
                ("gpt-5.4", "GPT-5.4", Some("Flagship")),
                ("gpt-5.3-codex", "GPT-5.3-Codex", Some("Coding")),
                ("o3", "o3", Some("Reasoning")),
                ("o4-mini", "o4-mini", Some("Fast")),
            ],
            None,
            &[
                ("low", "Low"),
                ("medium", "Medium"),
                ("high", "High"),
                ("xhigh", "Extra high"),
            ],
        ),
        catalogue(
            Harness::Antigravity,
            &[
                ("gemini-3-pro", "Gemini 3 Pro", Some("Flagship")),
                ("gemini-3-flash", "Gemini 3 Flash", Some("Fast")),
                ("gemini-2.5-pro", "Gemini 2.5 Pro", Some("Stable")),
            ],
            None,
            &[
                ("off", "Off"),
                ("low", "Low"),
                ("medium", "Medium"),
                ("high", "High"),
            ],
        ),
    ];
    fixture.update(|view, window, cx| {
        for catalogue in catalogues {
            view.snapshot_engine_event(
                EngineEvent::HarnessCatalogueChanged { catalogue },
                window,
                cx,
            );
        }
        for (tab, model) in [
            ("claude", MODEL),
            ("codex", "gpt-5.3-codex"),
            ("antigravity", "gemini-3-pro"),
        ] {
            view.set_snapshot_pref(Change::TogglePin(tab.into(), model.into()), window, cx);
        }
    })
}

fn catalogue(
    harness: Harness,
    models: &[(&str, &str, Option<&str>)],
    default: Option<&str>,
    levels: &[(&str, &str)],
) -> HarnessCatalogue {
    HarnessCatalogue {
        models: models
            .iter()
            .map(|&(id, label, description)| CatalogueModel {
                id: id.into(),
                label: label.into(),
                description: description.map(str::to_owned),
                reasoning_levels: None,
                default_reasoning_level: None,
            })
            .collect(),
        default_model: default.map(str::to_owned),
        reasoning_levels: levels
            .iter()
            .map(|&(id, label)| ReasoningLevel {
                id: id.into(),
                label: label.into(),
                description: None,
            })
            .collect(),
        default_reasoning_level: Some("medium".into()),
        ..HarnessCatalogue::empty(CatalogueKey::Harness { harness })
    }
}
