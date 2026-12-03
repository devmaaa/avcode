//! Exact values drawn outside the row review: a launch's model and folder,
//! and a question's option labels, marked as the review marks them.

use std::time::Duration;

use avcode_engine::{EngineConfig, Script, ScriptDelegation, ScriptDelegationMatch, ScriptTool};
use avcode_events::{
    Delegate, DelegationCall, Harness, PermissionMode, Question, QuestionOption, QuestionRequest,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size};

use super::{Fixture, Result};
use crate::composer::reviewed_value;
use crate::thread::questions::DecisionId;

const SCRIPT: &str = "reviewed-values";
// The checker's values: a minus sign in the model, a Cyrillic а as the
// last folder name.
const MODEL: &str = "gpt\u{2212}5";
const FOLDER: &str = "/tmp/reviewed/\u{430}";

pub(super) fn check() -> Result<()> {
    launch()?;
    question_option()?;
    notes_are_true()?;
    log::info!(
        "Reviewed values passed: a launch's model and folder, Copy's scope, question options \
         with a real and a spelled-out invisible, the answered row, and the checker's three \
         notes, each true for its row."
    );
    Ok(())
}

/// Every drawn value line, with how many spans it underlines and how many
/// markers it has.
fn drawn(fixture: &mut Fixture) -> Result<Vec<(String, usize, usize)>> {
    reviewed_value::record();
    fixture.window(|window, _| window.refresh())?;
    fixture.frame()?;
    Ok(reviewed_value::take())
}

fn note(fixture: &mut Fixture, id: &'static str) -> Result<Option<String>> {
    fixture.window(|window, _| {
        window
            .try_find(id)
            .and_then(|node| node.label().map(str::to_owned))
    })
}

fn launch() -> Result<()> {
    let config = EngineConfig::default()
        .script_delay_factor(0.)
        .delegation_script(Harness::Codex, MODEL, Script::new())
        .script(
            SCRIPT,
            Script::new()
                .delegation(ScriptDelegation::Submit {
                    bind: SCRIPT.into(),
                    tool: ScriptTool::Call(DelegationCall::Delegate(Delegate {
                        client_request_id: SCRIPT.into(),
                        title: Some("Check the prepared report".into()),
                        task: "Check the replay order and report back.".into(),
                        harness: Some(Harness::Codex),
                        model: Some(MODEL.into()),
                        permission_mode: Some(PermissionMode::FullAccess),
                    })),
                })
                .delegation(ScriptDelegation::Branch {
                    bind: SCRIPT.into(),
                    outcome: ScriptDelegationMatch::Success,
                    matched: Vec::new(),
                    otherwise: Vec::new(),
                })
                .on_wake(Script::new()),
        );
    let mut fixture = Fixture::with_config(config, size(px(1080.), px(760.)), ThemeMode::Light)?;
    fixture.update(|view, _, cx| {
        view.start_prepared(SCRIPT, None, Some(FOLDER.into()), cx);
    })?;
    fixture.wait("the prepared parent thread", |view| {
        view.active_tab()
            .is_some_and(crate::thread_tab::ThreadTab::ready)
    })?;
    fixture.prompt("Launch the prepared check.")?;
    fixture.wait("the launch request", |view| {
        view.active_tab().is_some_and(|tab| {
            let Some(DecisionId::Permission(id)) = tab.decisions.order().first() else {
                return false;
            };
            tab.permission_review(id)
                .is_some_and(|review| review.details.launch.is_some())
        })
    })?;
    fixture.permission_ready()?;
    let lines = drawn(&mut fixture)?;
    let model = lines.iter().find(|(text, ..)| text.contains(MODEL));
    let folder = lines.iter().find(|(text, ..)| text.contains(FOLDER));
    let warning = note(&mut fixture, "permission-review-confusables")?;
    // Copy takes the reviewed input; its label says the values are not in it.
    let copy = note(&mut fixture, "permission-copy-all")?;
    if copy
        .as_deref()
        .is_none_or(|copy| !copy.contains("not included"))
    {
        return Err(format!("Copy all did not name its scope: {copy:?}").into());
    }
    if model.is_none_or(|(_, marks, _)| *marks != 1)
        || folder.is_none_or(|(_, marks, _)| *marks != 1)
        || !warning.as_deref().is_some_and(|warning| {
            warning.starts_with(
                "2 characters resemble others: “\u{2212}” (U+2212) looks like “-”, “\u{430}” (U+0430) looks like “a”.",
            )
        })
    {
        return Err(
            format!("the launch values were drawn as {lines:?} with the note {warning:?}").into(),
        );
    }
    Ok(())
}

fn question_option() -> Result<()> {
    // The label is the answer, verbatim: `pаypal` with a Cyrillic а.
    let label = "Deploy to p\u{430}ypal";
    let request = QuestionRequest {
        title: Some("Prepared question".into()),
        questions: vec![Question {
            key: "target".into(),
            text: "Where should the report go?".into(),
            options: vec![
                QuestionOption {
                    label: label.into(),
                    description: None,
                },
                QuestionOption {
                    label: "Keep it local".into(),
                    description: None,
                },
                // The checker's pair: a real invisible and its spelling.
                QuestionOption {
                    label: REAL.into(),
                    description: None,
                },
                QuestionOption {
                    label: SPELLED.into(),
                    description: None,
                },
            ],
            required: true,
            ..Default::default()
        }],
        ..Default::default()
    };
    let config = EngineConfig::default()
        .script_delay_factor(0.)
        .script(SCRIPT, Script::new().ask_question(Duration::ZERO, request));
    let mut fixture = Fixture::with_config(config, size(px(1080.), px(760.)), ThemeMode::Light)?;
    fixture.start(SCRIPT, None)?;
    fixture.prompt("Ask the prepared question.")?;
    fixture.wait("the prepared question", |view| {
        view.active_tab().is_some_and(|tab| {
            tab.decisions.order().iter().any(|decision| {
                matches!(decision, DecisionId::Question(id) if view.waiting_question_for_snapshot(&tab.info.id, id))
            })
        })
    })?;
    fixture.permission_ready()?;
    let lines = drawn(&mut fixture)?;
    let option = lines.iter().find(|(text, ..)| text == label);
    let plain = lines.iter().find(|(text, ..)| text == "Keep it local");
    let real = lines
        .iter()
        .find(|(text, ..)| text == "local⟨U+200B⟩folder");
    let spelled = lines
        .iter()
        .find(|(text, ..)| text == "local⟨U+27E8⟩U+200B⟨U+27E9⟩folder");
    let warning = note(&mut fixture, "question-option-confusables")?;
    if option.is_none_or(|(_, marks, _)| *marks != 1)
        || plain.is_none_or(|(_, marks, _)| *marks != 0)
        || real.is_none_or(|(_, _, markers)| *markers != 1)
        || spelled.is_none_or(|(_, _, markers)| *markers != 2)
        || !warning.as_deref().is_some_and(|warning| {
            warning.starts_with("1 character resembles another: “\u{430}” (U+0430)")
        })
    {
        return Err(format!(
            "the question options were drawn as {lines:?} with the note {warning:?}"
        )
        .into());
    }
    // The resolved row draws the answer as the option was drawn, as its
    // own value.
    fixture.click("question-option-0-0")?;
    fixture.frame()?;
    fixture.click("question-send")?;
    fixture.wait("the answered question", |view| {
        view.active_tab().is_some_and(|tab| {
            tab.copy.borrow().items().iter().any(|item| {
                matches!(
                    item,
                    crate::thread::Item::Question {
                        outcome: Some(avcode_events::QuestionOutcome::Answered { .. }),
                        ..
                    }
                )
            })
        })
    })?;
    fixture.frame()?;
    let lines = drawn(&mut fixture)?;
    if !lines
        .iter()
        // The answer row has no note: the marked letter is spelled out.
        .any(|(text, marks, _)| text == "Deploy to p⟨U+0430⟩ypal" && *marks == 1)
    {
        return Err(format!("the answered row drew {lines:?}").into());
    }
    Ok(())
}

const REAL: &str = "local\u{200b}folder";
const SPELLED: &str = "local⟨U+200B⟩folder";

fn question(labels: &[&str]) -> Result<Fixture> {
    let request = QuestionRequest {
        title: Some("Prepared question".into()),
        questions: vec![Question {
            key: "value".into(),
            text: "Which value should be used?".into(),
            options: labels
                .iter()
                .map(|&label| QuestionOption {
                    label: label.into(),
                    description: None,
                })
                .collect(),
            required: true,
            ..Default::default()
        }],
        ..Default::default()
    };
    let config = EngineConfig::default()
        .script_delay_factor(0.)
        .script(SCRIPT, Script::new().ask_question(Duration::ZERO, request));
    let mut fixture = Fixture::with_config(config, size(px(1080.), px(760.)), ThemeMode::Light)?;
    fixture.start(SCRIPT, None)?;
    fixture.prompt("Ask the prepared question.")?;
    fixture.wait("the prepared question", |view| {
        view.active_tab().is_some_and(|tab| {
            tab.decisions.order().iter().any(|decision| {
                matches!(decision, DecisionId::Question(id) if view.waiting_question_for_snapshot(&tab.info.id, id))
            })
        })
    })?;
    fixture.permission_ready()?;
    Ok(fixture)
}

/// Two labels, the second as drawn, the id of its note, and what the note
/// must say.
type NoteCase = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    fn(&str) -> bool,
);

/// The checker's three cases (S1): a decomposed letter spelled out beside
/// its composed form, a single code point that composition replaces, and a
/// letter marked only for its script. Each note says what was done to the
/// row above it, and only that.
fn notes_are_true() -> Result<()> {
    const NFC: &str = "not stored in composed form (Unicode NFC)";
    let cases: [NoteCase; 3] = [
        (
            "Caf\u{e9}",
            "Cafe\u{301}",
            "Caf⟨U+0065⟩⟨U+0301⟩",
            "question-option-uncomposed",
            |note| {
                note.contains(NFC)
                    && note.contains("shown as code points")
                    && !note.contains("drawn composed")
            },
        ),
        (
            "\u{c5}lesund",
            "\u{212b}lesund",
            "⟨U+212B⟩lesund",
            "question-option-uncomposed",
            |note| note.contains(NFC) && !note.contains("decomposed"),
        ),
        (
            "archive",
            "x\u{65b0}",
            "x\u{65b0}",
            "question-option-scripts",
            |note| note.contains("underlined for its script (Han)") && !note.contains("resemble"),
        ),
    ];
    for (a, b, shown, id, true_note) in cases {
        let mut fixture = question(&[a, b])?;
        let lines = drawn(&mut fixture)?;
        let text = note(&mut fixture, id)?;
        let resemblance = note(&mut fixture, "question-option-confusables")?;
        if !lines.iter().any(|(text, ..)| text == shown)
            || !text.as_deref().is_some_and(true_note)
            || resemblance.is_some()
        {
            return Err(format!(
                "{a:?} and {b:?} were drawn as {lines:?} with the note {text:?} and the \
                 resemblance note {resemblance:?}"
            )
            .into());
        }
    }
    Ok(())
}
