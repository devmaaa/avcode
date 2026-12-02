//! The harness shelf's worst-case catalogues and discovery, fed as the
//! engine reports them: labels at the engine's 120-character limit,
//! descriptions at 400, ids at 200 bytes, sixteen levels, 128 models for
//! the maximum, one model with one level, and no models at all.

use std::path::PathBuf;

use avcode_events::{
    CatalogueKey, CatalogueModel, DiscoveryResult, EngineEvent, Harness, HarnessCatalogue,
    HarnessDiscovery, Installation, LoginState, ReasoningLevel, VersionState,
};

use super::Data;
use crate::preferences::Change;
use crate::snapshots::{Fixture, Result};

/// The open thread's model as the harness reports it: a 200-byte id.
pub(super) fn long_id() -> String {
    let mut id = String::from("claude-opus-4-6-20261130-extended-thinking-1m-context-");
    while id.len() < 200 {
        id.push_str("preview-");
    }
    id.truncate(200);
    id
}

const LONG_LABEL: &str = "Claude Opus 4.6 (1M context, extended thinking, priority tier) — Paramètres de confidentialité et de sécurité activés";
const LONG_DESCRIPTION: &str = "Our most capable model for long, careful work across very large codebases. Uses more of your plan's limit per message than the other models; on the Pro plan this can exhaust the five-hour window in about forty long messages. Benachrichtigungseinstellungen apply. Đặng Thị Ngọc Hân recommends it for migrations and audits.";

fn model(id: &str, label: &str, description: Option<&str>) -> CatalogueModel {
    CatalogueModel {
        id: id.into(),
        label: label.into(),
        description: description.map(str::to_owned),
        reasoning_levels: None,
        default_reasoning_level: None,
    }
}

fn level(id: &str, label: &str) -> ReasoningLevel {
    ReasoningLevel {
        id: id.into(),
        label: label.into(),
        description: None,
    }
}

fn catalogue(
    harness: Harness,
    models: Vec<CatalogueModel>,
    levels: Vec<ReasoningLevel>,
) -> HarnessCatalogue {
    HarnessCatalogue {
        default_model: models.first().map(|model| model.id.clone()),
        default_reasoning_level: levels.get(1).map(|level| level.id.clone()),
        models,
        reasoning_levels: levels,
        harness_version: Some("2.1.14-nightly.20261130+sha.9f8e7d6c5b4a".into()),
        ..HarnessCatalogue::empty(CatalogueKey::Harness { harness })
    }
}

fn worst_models(count: usize) -> Vec<CatalogueModel> {
    let base = [
        model(&long_id(), LONG_LABEL, Some(LONG_DESCRIPTION)),
        model("o", "o", None),
        model(
            "gpt-5.3-codex-max-xhigh",
            "GPT-5.3-Codex-Max",
            Some("Flagship"),
        ),
        model(
            "benachrichtigung",
            "Benachrichtigungseinstellungen",
            Some("Deutsch"),
        ),
        model("ar", "نموذج المراجعة السريعة", Some("من اليمين إلى اليسار")),
        model(
            "markup",
            "<b>Opus</b> &amp; **Sonnet**",
            Some("<script>alert(1)</script>"),
        ),
        model("cjk", "王秀英模型", None),
    ];
    (0..count)
        .map(|index| {
            let mut entry = base[index % base.len()].clone();
            if index >= base.len() {
                entry.id = format!("{}-{index}", entry.id.chars().take(180).collect::<String>());
                entry.label = format!("{} {index}", entry.label);
            }
            entry
        })
        .collect()
}

fn worst_levels() -> Vec<ReasoningLevel> {
    let labels = [
        "Off",
        "Minimal",
        "Low",
        "Medium",
        "High",
        "Extra high",
        "Max",
        "Ultra (uses your whole five-hour limit)",
        "Benachrichtigungseinstellungen",
        "J",
        "高",
        "عالٍ",
        "<b>Max</b>",
        "1,284 tokens",
        "Medium (default)",
        "Ludicrous",
    ];
    labels
        .iter()
        .enumerate()
        .map(|(index, label)| level(&format!("level-{index}"), label))
        .collect()
}

fn catalogues(data: Data) -> Vec<HarnessCatalogue> {
    let harnesses = [Harness::ClaudeCode, Harness::Codex, Harness::Antigravity];
    harnesses
        .into_iter()
        .map(|harness| match data {
            Data::Worst | Data::Failed => catalogue(harness, worst_models(7), worst_levels()),
            Data::Maximum => catalogue(harness, worst_models(128), worst_levels()),
            Data::One => catalogue(harness, vec![model("j", "J", None)], vec![level("j", "J")]),
            Data::Empty => HarnessCatalogue::empty(CatalogueKey::Harness { harness }),
        })
        .collect()
}

/// Claude Code with a long nightly version; Codex installed twice, the
/// first one too old; Antigravity not signed in.
fn discovery(data: Data) -> Vec<HarnessDiscovery> {
    if data == Data::Empty {
        return Vec::new();
    }
    let found = |path: &str, version: &str, login| Installation {
        real_path: PathBuf::from(path),
        executable: PathBuf::from(path),
        version: VersionState::Known {
            version: version.into(),
        },
        login,
        readiness: crate::snapshots::thread_setup::prepared_readiness(login),
    };
    let signed_in = || LoginState::SignedIn {
        kind: Default::default(),
    };
    vec![
        HarnessDiscovery {
            harness: Harness::ClaudeCode,
            installations: vec![found(
                "/Users/aleksandra.wisniewska-kowalczyk/.local/share/claude/versions/2.1.14-nightly.20261130+sha.9f8e7d6c5b4a/claude",
                "2.1.14-nightly.20261130+sha.9f8e7d6c5b4a",
                signed_in(),
            )],
            ..HarnessDiscovery::default()
        },
        HarnessDiscovery {
            harness: Harness::Codex,
            installations: vec![
                found("/usr/local/bin/codex", "0.1.0", signed_in()),
                found("/opt/homebrew/bin/codex", "0.48.0", signed_in()),
            ],
            ..HarnessDiscovery::default()
        },
        HarnessDiscovery {
            harness: Harness::Antigravity,
            installations: vec![found(
                "/opt/homebrew/bin/agy",
                "1.8.2",
                LoginState::NotSignedIn,
            )],
            ..HarnessDiscovery::default()
        },
    ]
}

/// Report `data`'s catalogues and discovery, and pin the long model.
pub(super) fn apply(data: Data, fixture: &mut Fixture) -> Result<()> {
    let harnesses = discovery(data);
    let pin = data != Data::Empty && data != Data::One;
    fixture.update(|view, window, cx| {
        for catalogue in catalogues(data) {
            view.snapshot_engine_event(
                EngineEvent::HarnessCatalogueChanged { catalogue },
                window,
                cx,
            );
        }
        view.apply_batch(
            vec![EngineEvent::DiscoveryFinished {
                result: DiscoveryResult::Completed {
                    harnesses,
                    warning: None,
                },
            }],
            window,
            cx,
        );
        if pin {
            for tab in ["claude", "codex", "antigravity"] {
                view.set_snapshot_pref(Change::TogglePin(tab.into(), long_id()), window, cx);
            }
        }
    })
}
