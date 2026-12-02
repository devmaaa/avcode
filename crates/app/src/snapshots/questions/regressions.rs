//! Exercise answer and digit shortcuts with real focus and layout transitions.

use std::time::Duration;

use avcode_engine::{EngineConfig, Script};
use avcode_events::{Question, QuestionOption, QuestionOutcome, QuestionRequest};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Focusable as _, Pixels, Size, px, size};

use super::{Fixture, Result, answered, visible, wait_card, wait_resolution};

const SCRIPT: &str = "optional-replay-questions";
const TITLE: &str = "Replay choices";

pub(super) fn check() -> Result<()> {
    optional_answer()?;
    digits_after_resize()
}

fn opened(count: usize, dimensions: Size<Pixels>) -> Result<Fixture> {
    let questions = (0..count)
        .map(|index| Question {
            key: format!("check-{index}"),
            text: format!("Which check should run for entry {}?", index + 1),
            options: ["Tests", "Lint"]
                .into_iter()
                .take(if index == 1 { 2 } else { 1 })
                .map(|label| QuestionOption {
                    label: label.into(),
                    description: None,
                })
                .collect(),
            ..Default::default()
        })
        .collect();
    let script = Script::new().ask_question(
        Duration::ZERO,
        QuestionRequest {
            title: Some(TITLE.into()),
            questions,
            ..Default::default()
        },
    );
    let config = EngineConfig::default()
        .script_delay_factor(0.)
        .script(SCRIPT, script);
    let mut fixture = Fixture::with_config(config, dimensions, ThemeMode::Light)?;
    fixture.start(SCRIPT, None)?;
    fixture.prompt("Choose the checks for the replay.")?;
    wait_card(&mut fixture)?;
    fixture.permission_ready()?;
    Ok(fixture)
}

fn optional_answer() -> Result<()> {
    let mut fixture = opened(1, size(px(1080.), px(760.)))?;
    fixture.window(|window, cx| {
        let owner = window.find("question-owner");
        let title = window.find("question-title");
        if !owner
            .label()
            .is_some_and(|label| label.starts_with("Question from "))
            || title.label() != Some(TITLE)
            || owner.bounds().top() >= title.bounds().top()
        {
            return Err("the harness title replaced the question's owner line");
        }
        if window.find("question-send").disabled() != Some(true) {
            return Err("Send answer was enabled for a blank optional question");
        }
        window.click("question-send", cx);
        Ok(())
    })??;
    press(&mut fixture, "cmd-shift-a")?;
    press(&mut fixture, "cmd-enter")?;
    if !visible(&mut fixture, "question-send")? {
        return Err("an empty optional question was answered".into());
    }
    press(&mut fixture, "1")?;
    if fixture.window(|window, _| window.find("question-send").disabled())? == Some(true) {
        return Err("choosing an optional answer did not enable Send answer".into());
    }
    composer_cannot_answer(&mut fixture)?;
    fixture.click("question-decline")?;
    wait_resolution(&mut fixture, &QuestionOutcome::Declined)
}

fn composer_cannot_answer(fixture: &mut Fixture) -> Result<()> {
    let composer = fixture.read(|view| view.snapshot_composer());
    for text in ["", "Keep writing this draft"] {
        // The question is the deck's front card; the person tucks the deck
        // and writes in the composer under it.
        fixture.update(|view, window, cx| view.tuck_deck(window, cx))?;
        fixture.frame()?;
        fixture.window(|window, cx| {
            composer.update(cx, |input, cx| {
                input.set_value(text, window, cx);
                input.focus_handle(cx).focus(window, cx);
            });
        })?;
        fixture.frame()?;
        press(fixture, "cmd-enter")?;
        // ⌘⇧A brings the question back to the front, still unanswered;
        // it settles there before it takes an answer.
        press(fixture, "cmd-shift-a")?;
        fixture.permission_ready()?;
        if !fixture.window(|window, _| {
            window
                .try_find("question-send")
                .is_some_and(|button| button.visible() && button.disabled() != Some(true))
        })? {
            return Err(format!("the composer answered a question with draft {text:?}").into());
        }
    }
    Ok(())
}

fn digits_after_resize() -> Result<()> {
    let mut fixture = opened(3, size(px(670.), px(440.)))?;
    fixture.click("question-step-next")?;
    fixture.frame()?;
    fixture.click("question-step-next")?;
    fixture.frame()?;
    let dimensions = size(px(1080.), px(760.));
    fixture.window(|window, _| window.resize(dimensions))?;
    fixture
        .cx
        .simulate_window_scale_factor_change(fixture.window.into(), 1.);
    // The resize moved the card's choices: it settles again where it is.
    fixture.permission_ready()?;
    let viewport = fixture.window(|window, _| window.viewport_size())?;
    let first = visible(&mut fixture, "question-option-0-0")?;
    let stepper = visible(&mut fixture, "question-step-next")?;
    if viewport != dimensions || !first || stepper {
        return Err(format!("the resized card did not show all questions ({viewport:?}, first {first}, stepper {stepper})").into());
    }
    press(&mut fixture, "1")?;
    fixture.click("question-option-1-0")?;
    press(&mut fixture, "2")?;
    press(&mut fixture, "cmd-enter")?;
    wait_resolution(
        &mut fixture,
        &answered(&[("check-0", &["Tests"], None), ("check-1", &["Lint"], None)]),
    )
}

fn press(fixture: &mut Fixture, key: &str) -> Result<()> {
    fixture.window(|window, cx| window.press(key, cx))?;
    fixture.frame()?;
    Ok(())
}
