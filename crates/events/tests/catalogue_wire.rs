//! The serialized form of the harness catalogue and the model choice. Saved
//! thread logs and saved catalogues must read in every later avcode, so these
//! tests pin the JSON exactly.

// Helpers in a test file fail the test by panicking; that is their job.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use avcode_events::{
    CatalogueKey, CatalogueModel, Command, DriverSpec, EngineEvent, Harness, HarnessCatalogue,
    ModelChoice, ModelChoiceRefusal, PermissionMode, ReasoningLevel, RejectionKind, RequestId,
    ThreadEvent, ThreadId, ThreadInfo, ThreadSummary,
};
use serde_json::{Value, json};

fn round_trip<T>(value: &T) -> Value
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let json = serde_json::to_value(value).expect("serializes");
    let back: T = serde_json::from_value(json.clone()).expect("deserializes");
    assert_eq!(&back, value);
    json
}

fn chosen(model: &str, level: &str) -> ModelChoice {
    ModelChoice {
        model: Some(model.into()),
        reasoning_level: Some(level.into()),
    }
}

fn catalogue() -> HarnessCatalogue {
    HarnessCatalogue {
        key: CatalogueKey::Harness {
            harness: Harness::Codex,
        },
        models: vec![
            CatalogueModel {
                id: "large".into(),
                label: "Large".into(),
                description: Some("Deep work".into()),
                reasoning_levels: None,
                default_reasoning_level: Some("high".into()),
            },
            CatalogueModel {
                id: "quick".into(),
                label: "Quick".into(),
                description: None,
                reasoning_levels: Some(vec!["low".into()]),
                default_reasoning_level: None,
            },
        ],
        default_model: Some("large".into()),
        reasoning_levels: vec![
            ReasoningLevel {
                id: "low".into(),
                label: "Low".into(),
                description: None,
            },
            ReasoningLevel {
                id: "high".into(),
                label: "High".into(),
                description: Some("Thinks longer".into()),
            },
        ],
        default_reasoning_level: Some("low".into()),
        harness_version: Some("0.171.0".into()),
        reported_at_ms: 1_000,
        installation: None,
        stale: false,
    }
}

#[test]
fn a_catalogue_keeps_its_wire_shape() {
    assert_eq!(
        round_trip(&catalogue()),
        json!({
            "key": {"type": "harness", "harness": "codex"},
            "models": [
                {"id": "large", "label": "Large", "description": "Deep work",
                 "default_reasoning_level": "high"},
                {"id": "quick", "label": "Quick", "reasoning_levels": ["low"]},
            ],
            "default_model": "large",
            "reasoning_levels": [
                {"id": "low", "label": "Low"},
                {"id": "high", "label": "High", "description": "Thinks longer"},
            ],
            "default_reasoning_level": "low",
            "harness_version": "0.171.0",
            "reported_at_ms": 1000,
        })
    );
}

#[test]
fn every_catalogue_key_keeps_its_wire_shape() {
    for (key, expected) in [
        (
            CatalogueKey::Harness {
                harness: Harness::ClaudeCode,
            },
            json!({"type": "harness", "harness": "claude_code"}),
        ),
        (
            CatalogueKey::Prepared {
                harness: Harness::Antigravity,
            },
            json!({"type": "prepared", "harness": "antigravity"}),
        ),
        (CatalogueKey::Scripted, json!({"type": "scripted"})),
    ] {
        assert_eq!(round_trip(&key), expected);
    }
    assert_eq!(
        serde_json::from_value::<CatalogueKey>(json!({"type": "remote"})).unwrap(),
        CatalogueKey::Unknown
    );
}

#[test]
fn a_sparse_or_newer_catalogue_still_reads() {
    let read: HarnessCatalogue = serde_json::from_value(json!({
        "key": {"type": "scripted"},
        "models": [{"id": "only", "speed": "fast"}],
        "tiers": ["flex"],
    }))
    .unwrap();
    assert_eq!(read.models[0].label, "");
    assert_eq!(read.models[0].reasoning_levels, None);
    assert!(read.reasoning_levels.is_empty());
    assert_eq!(read.default_model, None);
    assert_eq!(read.reported_at_ms, 0);
}

#[test]
fn a_model_offers_its_own_levels_or_every_level() {
    let catalogue = catalogue();
    let ids = |model| {
        catalogue
            .levels_for(model)
            .into_iter()
            .map(|level| level.id.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(Some("large")), ["low", "high"]);
    assert_eq!(ids(Some("quick")), ["low"]);
    assert_eq!(ids(Some("unlisted")), ["low", "high"]);
    assert_eq!(ids(None), ["low", "high"]);
    assert_eq!(catalogue.default_level_for(Some("large")), Some("high"));
    assert_eq!(catalogue.default_level_for(Some("quick")), Some("low"));
    assert_eq!(catalogue.default_level_for(None), Some("low"));
}

#[test]
fn the_engine_answers_with_catalogues_and_their_changes() {
    assert_eq!(
        round_trip(&Command::ListHarnessCatalogues {
            request: RequestId(7)
        }),
        json!({"type": "list_harness_catalogues", "request": 7})
    );
    assert_eq!(
        round_trip(&EngineEvent::HarnessCatalogues {
            request: RequestId(7),
            catalogues: vec![HarnessCatalogue::empty(CatalogueKey::Scripted)],
        }),
        json!({"type": "harness_catalogues", "request": 7, "catalogues": [
            {"key": {"type": "scripted"}, "models": [], "reasoning_levels": [], "reported_at_ms": 0}
        ]})
    );
    assert_eq!(
        round_trip(&EngineEvent::HarnessCatalogueChanged {
            catalogue: HarnessCatalogue::empty(CatalogueKey::Harness {
                harness: Harness::ClaudeCode
            }),
        }),
        json!({"type": "harness_catalogue_changed", "catalogue": {
            "key": {"type": "harness", "harness": "claude_code"},
            "models": [], "reasoning_levels": [], "reported_at_ms": 0
        }})
    );
}

#[test]
fn the_engine_acknowledges_a_saved_model_choice_by_request() {
    assert_eq!(
        round_trip(&EngineEvent::ModelChoiceAccepted {
            thread: ThreadId::new("a"),
            request: RequestId(8),
        }),
        json!({"type": "model_choice_accepted", "thread": "a", "request": 8}),
    );
}

#[test]
fn a_thread_starts_on_a_chosen_model_and_level() {
    assert_eq!(
        round_trip(&Command::StartThread {
            choice: chosen("large", "high"),
            request: RequestId(3),
            driver: DriverSpec::Codex,
            parent: None,
            working_directory: Some("/project".into()),
            permission_mode: PermissionMode::Ask,
            initial_prompt: None,
        }),
        json!({
            "type": "start_thread", "request": 3, "driver": {"driver": "codex"},
            "working_directory": "/project", "permission_mode": "ask",
            "model": "large", "reasoning_level": "high",
        })
    );
    let Command::StartThread { choice, .. } = serde_json::from_value(json!({
        "type": "start_thread", "request": 3, "driver": {"driver": "claude"},
        "working_directory": "/project",
    }))
    .unwrap() else {
        panic!("a start without a choice still reads as a start");
    };
    assert!(choice.is_harness_default());
}

#[test]
fn a_thread_changes_its_model_choice() {
    assert_eq!(
        round_trip(&Command::SetModelChoice {
            thread: ThreadId::new("t1"),
            choice: ModelChoice {
                model: None,
                reasoning_level: Some("max".into()),
            },
            request: Some(RequestId(9)),
        }),
        json!({"type": "set_model_choice", "thread": "t1", "reasoning_level": "max", "request": 9})
    );
    assert_eq!(
        round_trip(&Command::SetModelChoice {
            thread: ThreadId::new("t1"),
            choice: ModelChoice::default(),
            request: None,
        }),
        json!({"type": "set_model_choice", "thread": "t1"})
    );
    assert_eq!(
        round_trip(&RejectionKind::ModelChoiceInvalid),
        json!("model_choice_invalid")
    );
}

#[test]
fn model_choice_entries_keep_their_wire_shape() {
    for (event, expected) in [
        (
            ThreadEvent::ModelChoiceChanged {
                choice: chosen("large", "high"),
            },
            json!({"type": "model_choice_changed", "model": "large", "reasoning_level": "high"}),
        ),
        (
            ThreadEvent::ModelChoiceChanged {
                choice: ModelChoice::default(),
            },
            json!({"type": "model_choice_changed"}),
        ),
        (
            ThreadEvent::ReasoningLevelReported {
                level: "high".into(),
            },
            json!({"type": "reasoning_level_reported", "level": "high"}),
        ),
        (
            ThreadEvent::ModelChoiceRefused {
                model: Some("retired".into()),
                reasoning_level: None,
                reason: ModelChoiceRefusal::UnknownValue,
            },
            json!({"type": "model_choice_refused", "model": "retired", "reason": "unknown_value"}),
        ),
        (
            ThreadEvent::ModelChoiceRefused {
                model: None,
                reasoning_level: Some("max".into()),
                reason: ModelChoiceRefusal::Unsupported,
            },
            json!({"type": "model_choice_refused", "reasoning_level": "max", "reason": "unsupported"}),
        ),
    ] {
        assert_eq!(round_trip(&event), expected);
    }
    for (reason, expected) in [
        (ModelChoiceRefusal::Refused, "refused"),
        (ModelChoiceRefusal::NoAnswer, "no_answer"),
        (ModelChoiceRefusal::Unknown, "unknown"),
    ] {
        assert_eq!(round_trip(&reason), json!(expected));
    }
    assert_eq!(
        serde_json::from_value::<ThreadEvent>(json!({"type": "model_choice_refused"})).unwrap(),
        ThreadEvent::ModelChoiceRefused {
            model: None,
            reasoning_level: None,
            reason: ModelChoiceRefusal::Unknown,
        }
    );
}

#[test]
fn a_summary_carries_the_reported_level_and_the_choice() {
    let mut summary = ThreadSummary::new(
        ThreadInfo {
            id: ThreadId::new("t1"),
            parent: None,
            driver: DriverSpec::Codex,
        },
        "Title".into(),
        5,
    );
    summary.model = Some("large".into());
    summary.reasoning_level = Some("high".into());
    summary.model_choice = chosen("large", "high");
    assert_eq!(
        round_trip(&summary),
        json!({
            "id": "t1", "driver": {"driver": "codex"}, "title": "Title",
            "model": "large", "reasoning_level": "high",
            "model_choice": {"model": "large", "reasoning_level": "high"},
            "permission_mode": "ask", "created_at_ms": 5, "updated_at_ms": 5,
        })
    );
    let old: ThreadSummary = serde_json::from_value(json!({
        "id": "t1", "driver": {"driver": "codex"}, "title": "Title",
        "created_at_ms": 5, "updated_at_ms": 5,
    }))
    .unwrap();
    assert_eq!(old.reasoning_level, None);
    assert!(old.model_choice.is_harness_default());
}
