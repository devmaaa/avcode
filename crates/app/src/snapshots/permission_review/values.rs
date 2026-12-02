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
    log::info!("Reviewed values passed: a launch's model and folder, and a question option.");
    Ok(())
}

/// Every drawn value line, with how many spans it underlines.
fn drawn(fixture: &mut Fixture) -> Result<Vec<(String, usize)>> {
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
    let model = lines.iter().find(|(text, _)| text.contains(MODEL));
    let folder = lines.iter().find(|(text, _)| text.contains(FOLDER));
    let warning = note(&mut fixture, "permission-review-confusables")?;
    if model.is_none_or(|(_, marks)| *marks != 1)
        || folder.is_none_or(|(_, marks)| *marks != 1)
        || !warning.as_deref().is_some_and(|warning| {
            warning.starts_with(
                "2 marked characters (“\u{2212}” (U+2212) looks like “-” and Cyrillic)",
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
    let lines = drawn(&mut fixture)?;
    let option = lines.iter().find(|(text, _)| text == label);
    let plain = lines.iter().find(|(text, _)| text == "Keep it local");
    let warning = note(&mut fixture, "question-option-confusables")?;
    if option.is_none_or(|(_, marks)| *marks != 1)
        || plain.is_none_or(|(_, marks)| *marks != 0)
        || !warning
            .as_deref()
            .is_some_and(|warning| warning.starts_with("1 marked character (Cyrillic)"))
    {
        return Err(format!(
            "the question options were drawn as {lines:?} with the note {warning:?}"
        )
        .into());
    }
    Ok(())
}
