//! What a pick on the harness shelf sends, what the model control reads,
//! and the words for a choice the harness has not confirmed or refused.

use avcode_events::{HarnessCatalogue, ModelChoice, ModelChoiceRefusal};

use super::meter::{self, level_for};
use super::models;

/// The choice sent when the person picks `model` while `wanted` is the
/// level they asked for: the level stays when the model takes it, and
/// falls back to the model's default otherwise. Picking the harness's
/// default model sends it by name, since Codex and Antigravity keep their
/// last value when sent nothing.
pub(crate) fn pick_model(
    catalogue: &HarnessCatalogue,
    model: &str,
    wanted: Option<&str>,
) -> ModelChoice {
    ModelChoice {
        model: Some(model.to_owned()),
        reasoning_level: level_for(catalogue, Some(model), wanted).map(str::to_owned),
    }
}

/// The choice sent when the person picks `level` on the meter while it
/// shows `shown`'s levels: the chosen model stays as it was (the harness's
/// default stays the default) unless the meter shows another model.
pub(crate) fn pick_level(
    current: &ModelChoice,
    shown: Option<&str>,
    chosen: Option<&str>,
    level: &str,
) -> ModelChoice {
    ModelChoice {
        model: if shown == chosen {
            current.model.clone()
        } else {
            shown.map(str::to_owned)
        },
        reasoning_level: Some(level.to_owned()),
    }
}

/// The name of a model id: the catalogue's label, else the id itself.
pub(crate) fn model_name(catalogue: Option<&HarnessCatalogue>, id: &str) -> String {
    catalogue
        .and_then(|catalogue| catalogue.model(id))
        .map_or_else(|| id.to_owned(), models::label)
}

/// The word of a level id: the catalogue's label, else the id in capitals.
pub(crate) fn level_name(catalogue: Option<&HarnessCatalogue>, id: &str) -> Option<String> {
    catalogue
        .and_then(|catalogue| {
            catalogue
                .reasoning_levels
                .iter()
                .find(|level| level.id == id)
        })
        .map(meter::word)
        .or_else(|| crate::composer::reasoning_word(id))
}

/// The parts of a recorded choice the harness has not shown in use and has
/// not refused.
pub(crate) fn unconfirmed(
    choice: &ModelChoice,
    reported: (Option<&str>, Option<&str>),
    refused: (Option<&str>, Option<&str>),
) -> ModelChoice {
    let open = |chosen: &Option<String>, reported: Option<&str>, refused: Option<&str>| {
        chosen
            .clone()
            .filter(|id| Some(id.as_str()) != reported && Some(id.as_str()) != refused)
    };
    ModelChoice {
        model: open(&choice.model, reported.0, refused.0),
        reasoning_level: open(&choice.reasoning_level, reported.1, refused.1),
    }
}

/// The line for a choice not yet confirmed: before a turn it takes effect
/// with the next one; after, the harness has not said it is in use.
pub(crate) fn unconfirmed_note(
    catalogue: Option<&HarnessCatalogue>,
    pending: &ModelChoice,
    offered: bool,
) -> Option<String> {
    let what = choice_words(catalogue, pending)?;
    Some(if offered {
        format!("{what} was chosen; the harness has not said it is in use.")
    } else {
        format!("{what} takes effect with the next turn.")
    })
}

/// The line for a refusal, in words, naming the harness and the value.
pub(crate) fn refusal_note(
    harness: &str,
    catalogue: Option<&HarnessCatalogue>,
    refused: &ModelChoice,
    reason: ModelChoiceRefusal,
) -> String {
    let what = choice_words(catalogue, refused).unwrap_or_else(|| "the choice".into());
    match reason {
        ModelChoiceRefusal::UnknownValue => {
            format!("{harness} doesn’t know {what}. It goes on with its own; choose another.")
        }
        ModelChoiceRefusal::Refused => {
            format!("{harness} refused {what}. It goes on with its own; choose another.")
        }
        ModelChoiceRefusal::Unsupported => {
            format!("{harness} offers no way to choose {what}. It goes on with its own.")
        }
        ModelChoiceRefusal::NoAnswer => {
            format!(
                "{harness} didn’t answer the choice of {what} in time. It goes on with its own."
            )
        }
        ModelChoiceRefusal::Unknown => {
            format!("{harness} didn’t take {what}. It goes on with its own; choose another.")
        }
    }
}

/// "Deep · High", "Deep", or "High reasoning".
fn choice_words(catalogue: Option<&HarnessCatalogue>, choice: &ModelChoice) -> Option<String> {
    let model = choice.model.as_deref().map(|id| model_name(catalogue, id));
    let level = choice
        .reasoning_level
        .as_deref()
        .and_then(|id| level_name(catalogue, id));
    match (model, level) {
        (Some(model), Some(level)) => Some(format!("{model} · {level}")),
        (Some(model), None) => Some(model),
        (None, Some(level)) => Some(format!("{level} reasoning")),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use avcode_events::{
        CatalogueKey, CatalogueModel, HarnessCatalogue, ModelChoice, ModelChoiceRefusal,
        ReasoningLevel,
    };

    use super::{model_name, pick_level, pick_model, refusal_note, unconfirmed, unconfirmed_note};

    fn choice(model: Option<&str>, level: Option<&str>) -> ModelChoice {
        ModelChoice {
            model: model.map(str::to_owned),
            reasoning_level: level.map(str::to_owned),
        }
    }

    fn demo() -> HarnessCatalogue {
        let level = |id: &str, label: &str| ReasoningLevel {
            id: id.into(),
            label: label.into(),
            description: None,
        };
        let model = |id: &str, label: &str, levels: Option<Vec<&str>>| CatalogueModel {
            id: id.into(),
            label: label.into(),
            description: None,
            reasoning_levels: levels.map(|ids| ids.into_iter().map(str::to_owned).collect()),
            default_reasoning_level: None,
        };
        HarnessCatalogue {
            models: vec![
                model("deep", "Deep", None),
                model("balanced", "Balanced", None),
                model("quick", "Quick", Some(vec!["low", "medium"])),
                model("plain", "Plain", Some(vec![])),
            ],
            default_model: Some("balanced".into()),
            reasoning_levels: vec![
                level("low", "Low"),
                level("medium", "Medium"),
                level("high", "High"),
                level("max", "Max"),
            ],
            default_reasoning_level: Some("medium".into()),
            ..HarnessCatalogue::empty(CatalogueKey::Scripted)
        }
    }

    #[test]
    fn picking_a_model_keeps_a_level_it_takes_and_falls_back_otherwise() {
        let catalogue = demo();
        let cases = [
            ("deep", Some("max"), choice(Some("deep"), Some("max"))),
            ("quick", Some("max"), choice(Some("quick"), Some("medium"))),
            ("quick", Some("low"), choice(Some("quick"), Some("low"))),
            ("plain", Some("max"), choice(Some("plain"), None)),
            ("balanced", None, choice(Some("balanced"), Some("medium"))),
        ];
        for (model, wanted, expected) in cases {
            assert_eq!(pick_model(&catalogue, model, wanted), expected, "{model}");
        }
    }

    #[test]
    fn picking_a_level_keeps_the_model_unless_the_meter_shows_another() {
        let cases = [
            (
                choice(None, None),
                Some("balanced"),
                Some("balanced"),
                choice(None, Some("high")),
            ),
            (
                choice(Some("deep"), Some("low")),
                Some("deep"),
                Some("deep"),
                choice(Some("deep"), Some("high")),
            ),
            (
                choice(Some("deep"), None),
                Some("quick"),
                Some("deep"),
                choice(Some("quick"), Some("high")),
            ),
            (choice(None, None), None, None, choice(None, Some("high"))),
        ];
        for (current, shown, chosen, expected) in cases {
            assert_eq!(pick_level(&current, shown, chosen, "high"), expected);
        }
    }

    #[test]
    fn what_the_harness_has_not_confirmed_or_refused_stays_open() {
        let chosen = choice(Some("deep"), Some("max"));
        let cases = [
            ((None, None), (None, None), chosen.clone()),
            (
                (Some("deep"), Some("max")),
                (None, None),
                choice(None, None),
            ),
            (
                (Some("deep"), Some("high")),
                (None, None),
                choice(None, Some("max")),
            ),
            (
                (Some("balanced"), None),
                (None, Some("max")),
                choice(Some("deep"), None),
            ),
        ];
        for (reported, refused, expected) in cases {
            assert_eq!(unconfirmed(&chosen, reported, refused), expected);
        }
    }

    #[test]
    fn notes_say_what_was_chosen_in_words() {
        let catalogue = demo();
        let cases = [
            (
                choice(Some("deep"), Some("max")),
                false,
                Some("Deep · Max takes effect with the next turn."),
            ),
            (
                choice(None, Some("high")),
                false,
                Some("High reasoning takes effect with the next turn."),
            ),
            (
                choice(Some("gone"), None),
                true,
                Some("gone was chosen; the harness has not said it is in use."),
            ),
            (choice(None, None), false, None),
        ];
        for (pending, offered, expected) in cases {
            assert_eq!(
                unconfirmed_note(Some(&catalogue), &pending, offered).as_deref(),
                expected
            );
        }
        assert_eq!(
            refusal_note(
                "Codex",
                Some(&catalogue),
                &choice(None, Some("max")),
                ModelChoiceRefusal::Refused
            ),
            "Codex refused Max reasoning. It goes on with its own; choose another."
        );
        assert_eq!(
            refusal_note(
                "Codex",
                None,
                &choice(Some("x1"), None),
                ModelChoiceRefusal::UnknownValue
            ),
            "Codex doesn’t know x1. It goes on with its own; choose another."
        );
        assert_eq!(model_name(None, "id-only"), "id-only");
    }
}
