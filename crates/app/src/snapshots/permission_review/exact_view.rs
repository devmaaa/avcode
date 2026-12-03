//! The exact spelling, opened in place on every surface: the checker's
//! independent pairs must differ once it is open (by pointer), the two
//! pairs without glyphs must differ even without it, and the control works
//! by keyboard on the permission review, a question's choices and a
//! resolved answer.

use std::time::Duration;

use avcode_engine::{PermissionDetails, Script};
use avcode_events::{
    PermissionOption, PermissionOptionId, PermissionOptionKind, PermissionTarget, Question,
    QuestionOption, QuestionOutcome, QuestionRequest, ThreadEvent, ToolCall, ToolCallId, ToolKind,
};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ScrollDelta, point, px};

use super::sample::{Picture, compare, crop, fixture};
use super::{Fixture, Result};
use crate::thread::{Item, questions::DecisionId};

/// The checker's independent pairs (`independent_values`).
fn pairs() -> Vec<(&'static str, String, String)> {
    vec![
        ("ascii-edge", "Archive".into(), "Archive ".into()),
        (
            "space-widths",
            "Old\u{2002}Reports".into(),
            "Old\u{2003}Reports".into(),
        ),
        (
            "space-zero",
            "Old\u{2009}Reports".into(),
            "Old\u{200a}Reports".into(),
        ),
        ("arabic-digit-zero", "رقم٠".into(), "رقم۰".into()),
        ("arabic-digit-one", "رقم١".into(), "رقم۱".into()),
        ("myanmar-shan-zero", "Release၀".into(), "Release႐".into()),
        ("greek-word", "πορ".into(), "πσρ".into()),
        ("cyrillic-word", "передача".into(), "пҽредача".into()),
        (
            "marks-and-cgj",
            "q\u{323}\u{301}".into(),
            "q\u{323}\u{34f}\u{301}".into(),
        ),
        (
            "reordered-marks",
            "n\u{327}\u{307}".into(),
            "n\u{307}\u{327}".into(),
        ),
        ("orphan-mark", "\u{20dd}".into(), "◌\u{20dd}".into()),
        ("family-emoji", "👨‍👩‍👧".into(), "👨👩‍👧".into()),
        ("regional-emoji", "🇦🇦".into(), "🇦🇧".into()),
        ("literal-marker", "A\u{200b}B".into(), "A⟨U+200B⟩B".into()),
        ("literal-newline-marker", "A\nB".into(), "A⟨LF⟩B".into()),
        (
            "unicode16-egyptian",
            "sign-\u{13460}".into(),
            "sign-\u{13461}".into(),
        ),
        (
            "unicode17-tangut",
            "tag-\u{18d80}".into(),
            "tag-\u{18d81}".into(),
        ),
        ("musical", "note-\u{1d121}".into(), "note-\u{1d122}".into()),
        (
            "hangul-filler-sequence",
            "x\u{115f}\u{1160}".into(),
            "x\u{115f}".into(),
        ),
        (
            "long-ascii-edge",
            "W".repeat(500) + "A",
            "W".repeat(500) + "B",
        ),
        (
            "long-marker-edge",
            "route ".repeat(78) + "X\u{200c}",
            "route ".repeat(78) + "X\u{200d}",
        ),
    ]
}

/// The pairs the font draws no glyph for: they must differ inline.
const NO_GLYPH: [&str; 2] = ["unicode16-egyptian", "unicode17-tangut"];

pub(super) fn check() -> Result<()> {
    let mut failures = Vec::new();
    for (name, a, b) in pairs() {
        let inline = NO_GLYPH.contains(&name);
        for (surface, first, second) in surfaces(&a, &b, inline)? {
            if compare(&first, &second).1 == 0 {
                let how = if inline {
                    "inline"
                } else {
                    "with the exact spelling open"
                };
                failures.push(format!("{name} on {surface} draws alike {how}"));
            }
        }
    }
    keyboard()?;
    if !failures.is_empty() {
        return Err(failures.join("; ").into());
    }
    log::info!(
        "Exact spelling: the {} independent pairs differ with it open on the review, the choices and the answers; the no-glyph pairs differ inline; the control opens by pointer and by keyboard on all three.",
        pairs().len()
    );
    Ok(())
}

/// Each surface's two pictures. With `inline`, nothing is opened.
fn surfaces(a: &str, b: &str, inline: bool) -> Result<Vec<(&'static str, Picture, Picture)>> {
    let review_a = review(&format!("cat 'Project/{a}'"), !inline)?;
    let review_b = review(&format!("cat 'Project/{b}'"), !inline)?;
    let (option_a, option_b, answer_a, answer_b) = questions(a, b, !inline)?;
    Ok(vec![
        ("the permission review", review_a, review_b),
        ("the question choices", option_a, option_b),
        ("the resolved answers", answer_a, answer_b),
    ])
}

fn options() -> Vec<PermissionOption> {
    vec![
        PermissionOption {
            id: PermissionOptionId::new("allow"),
            label: "Allow".into(),
            kind: PermissionOptionKind::AllowOnce,
        },
        PermissionOption {
            id: PermissionOptionId::new("refuse"),
            label: "Refuse".into(),
            kind: PermissionOptionKind::RejectOnce,
        },
    ]
}

fn permission_fixture(command: &str) -> Result<Fixture> {
    let id = ToolCallId::new("exact-view");
    let mut call = ToolCall::new(id.clone(), "Prepared value", ToolKind::Execute);
    call.raw_input = Some(serde_json::json!({ "command": command }).to_string());
    let script = Script::new()
        .emit(Duration::ZERO, ThreadEvent::ToolCall(call))
        .ask_permission_with_details(
            Duration::ZERO,
            id,
            options(),
            PermissionDetails {
                kind: ToolKind::Execute,
                target: Some(PermissionTarget::CommandLine {
                    command: command.into(),
                }),
                ..Default::default()
            },
        );
    let mut fixture = fixture(script)?;
    fixture.wait("the permission", |view| {
        view.active_tab().is_some_and(|tab| {
            matches!(
                tab.decisions.order().first(),
                Some(DecisionId::Permission(_))
            )
        })
    })?;
    fixture.permission_ready()?;
    Ok(fixture)
}

/// The review's text, opened in full and scrolled to its end when folded,
/// with the exact spelling open when `exact`.
fn review(command: &str, exact: bool) -> Result<Picture> {
    let mut fixture = permission_fixture(command)?;
    if fixture.window(|window, _| window.try_find("permission-expand-target").is_some())? {
        fixture.click("permission-expand-target")?;
        fixture.frame()?;
    }
    if exact && fixture.window(|window, _| window.try_find("permission-exact").is_some())? {
        fixture.click("permission-exact")?;
        fixture.frame()?;
    }
    let area = fixture.window(|window, cx| {
        if window.try_find("permission-review-scrollbox").is_some() {
            window.scroll(
                "permission-review-scrollbox",
                ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
                cx,
            );
        }
        window
            .try_find("permission-review-scrollbox")
            .map(|node| node.bounds())
            .unwrap_or_else(|| window.find("permission-details").bounds())
    })?;
    fixture.frame()?;
    crop(&mut fixture, area, (0., 0., 0., 0.))
}

fn question_fixture(a: &str, b: &str) -> Result<Fixture> {
    let mut script = Script::new();
    for _ in 0..2 {
        script = script.ask_question(
            Duration::ZERO,
            QuestionRequest {
                title: Some("Prepared question".into()),
                questions: vec![Question {
                    key: "value".into(),
                    text: "Which value should be used?".into(),
                    options: [a, b]
                        .into_iter()
                        .map(|label| QuestionOption {
                            label: label.into(),
                            description: None,
                        })
                        .collect(),
                    required: true,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
    }
    fixture(script)
}

fn wait_question(fixture: &mut Fixture) -> Result<()> {
    fixture.wait("the question", |view| {
        view.active_tab().is_some_and(|tab| {
            tab.decisions.order().iter().any(|decision| {
                matches!(decision, DecisionId::Question(id) if view.waiting_question_for_snapshot(&tab.info.id, id))
            })
        })
    })?;
    fixture.permission_ready()
}

/// Answer the waiting question with `choice`; the answered row's index.
fn answer(fixture: &mut Fixture, choice: usize, answered: usize) -> Result<usize> {
    // A long choice can sit below the card's visible part: bring it in.
    let delta = if choice == 0 { 20_000. } else { -20_000. };
    fixture.window(|window, cx| {
        if window.try_find("question-scrollbox").is_some() {
            window.scroll(
                "question-scrollbox",
                ScrollDelta::Pixels(point(px(0.), px(delta))),
                cx,
            );
        }
    })?;
    fixture.frame()?;
    fixture.click(format!("question-option-0-{choice}"))?;
    fixture.frame()?;
    fixture.click("question-send")?;
    let mut row = None;
    fixture.wait("the answer", |view| {
        let Some(tab) = view.active_tab() else {
            return false;
        };
        let rows: Vec<usize> = tab
            .copy
            .borrow()
            .items()
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                matches!(
                    item,
                    Item::Question {
                        outcome: Some(QuestionOutcome::Answered { .. }),
                        ..
                    }
                )
            })
            .map(|(index, _)| index)
            .collect();
        row = (rows.len() == answered)
            .then(|| rows.last().copied())
            .flatten();
        row.is_some()
    })?;
    fixture.frame()?;
    row.ok_or_else(|| "no answered row".into())
}

/// The two choices, then each resolved answer, exact spelling open when
/// `exact` (and when the value has one).
fn questions(a: &str, b: &str, exact: bool) -> Result<(Picture, Picture, Picture, Picture)> {
    let mut fixture = question_fixture(a, b)?;
    wait_question(&mut fixture)?;
    for index in 0..2 {
        let toggle = format!("question-option-0-{index}-exact");
        if exact && fixture.window(|window, _| window.try_find(toggle.clone()).is_some())? {
            fixture.click(toggle)?;
            fixture.frame()?;
        }
    }
    let bounds = fixture.window(|window, _| {
        [0, 1].map(|index| window.find(format!("question-option-0-{index}")).bounds())
    })?;
    let option_a = crop(&mut fixture, bounds[0], (32., 2., 4., 2.))?;
    let option_b = crop(&mut fixture, bounds[1], (32., 2., 4., 2.))?;
    let mut answers = Vec::new();
    for (choice, answered) in [(0, 1), (1, 2)] {
        if choice == 1 {
            wait_question(&mut fixture)?;
        }
        let row = answer(&mut fixture, choice, answered)?;
        let toggle = format!("answer-{row}-value-0-exact");
        if exact && fixture.window(|window, _| window.try_find(toggle.clone()).is_some())? {
            fixture.click(toggle)?;
            fixture.frame()?;
        }
        let seq = fixture
            .read(|view| {
                let tab = view.active_tab()?;
                let thread = tab.copy.borrow();
                thread.item_seq(row)
            })
            .ok_or("no answered row")?;
        let bounds =
            fixture.window(|window, _| window.find(("thread-row", seq.0 as usize)).bounds())?;
        answers.push(crop(&mut fixture, bounds, (12., 2., 12., 3.))?);
    }
    let answer_b = answers.pop().ok_or("no second answer")?;
    let answer_a = answers.pop().ok_or("no first answer")?;
    Ok((option_a, option_b, answer_a, answer_b))
}

/// Tab until `id` has focus, then press space: the control's own words
/// change, and so does what is drawn.
fn by_keyboard(fixture: &mut Fixture, id: &str) -> Result<()> {
    for _ in 0..40 {
        if fixture.window(|window, _| {
            window
                .try_find(id.to_owned())
                .and_then(|node| node.focused())
        })? == Some(true)
        {
            let before = fixture
                .window(|window, _| window.find(id.to_owned()).label().map(str::to_owned))?;
            fixture.window(|window, cx| window.press("space", cx))?;
            fixture.frame()?;
            let after = fixture
                .window(|window, _| window.find(id.to_owned()).label().map(str::to_owned))?;
            if before == after {
                return Err(format!("{id} did not change by keyboard: {before:?}").into());
            }
            return Ok(());
        }
        fixture.window(|window, cx| window.press("tab", cx))?;
        fixture.frame()?;
    }
    Err(format!("{id} never took keyboard focus").into())
}

fn keyboard() -> Result<()> {
    let mut fixture = permission_fixture("cat 'Project/sign-\u{13460}'")?;
    by_keyboard(&mut fixture, "permission-exact")?;
    let mut fixture = question_fixture("sign-\u{13460}", "plain")?;
    wait_question(&mut fixture)?;
    by_keyboard(&mut fixture, "question-option-0-0-exact")?;
    let row = answer(&mut fixture, 0, 1)?;
    by_keyboard(&mut fixture, &format!("answer-{row}-value-0-exact"))
}
