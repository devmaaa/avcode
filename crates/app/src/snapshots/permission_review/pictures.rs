//! The seventh check's pairs, compared as drawn pictures: two options whose
//! labels differ only in what shaping can hide must look different on the
//! card, not only in the draw string.

use std::time::Duration;

use avcode_engine::{EngineConfig, Script};
use avcode_events::{Question, QuestionOption, QuestionRequest};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Bounds, Pixels, px, size};

use super::{Fixture, Result};
use crate::composer::reviewed_value;
use crate::thread::questions::DecisionId;

const SCRIPT: &str = "reviewed-pictures";
const WIDTH: f32 = 1080.;

/// Precomposed against decomposed, plain against an ignored selector, a
/// Latin against a Cyrillic letter under the same diaeresis, empty against
/// one space.
const PAIRS: [(&str, [&str; 2]); 4] = [
    ("composition", ["r\u{e9}sum\u{e9}", "re\u{301}sume\u{301}"]),
    ("selector", ["one place", "one\u{fe0e} place"]),
    ("diacritic", ["\u{65b0}\u{f6}", "\u{65b0}\u{4e7}"]),
    ("blank", ["", " "]),
];

/// A difference counts as visible when one device-pixel row differs over a
/// run at least this long: an underline, a marker or different letters. The
/// diaeresis pair differed by 114 scattered pixels before this change, all
/// inside the accent, which a reader cannot tell apart.
const VISIBLE_RUN: usize = 12;

pub(super) fn check() -> Result<()> {
    let mut failures = Vec::new();
    let mut measured = Vec::new();
    for (name, labels) in PAIRS {
        let mut fixture = asked(labels)?;
        reviewed_value::record();
        fixture.window(|window, _| window.refresh())?;
        fixture.frame()?;
        let lines = reviewed_value::take();
        let bounds = fixture.window(|window, _| {
            [0, 1].map(|index| window.find(format!("question-option-0-{index}")).bounds())
        })?;
        let image = fixture.cx.capture_screenshot(fixture.window.into())?;
        let scale = image.width() as f32 / WIDTH;
        let (width, height) = (image.width(), image.height());
        let (differing, run) = differing(
            (width, height),
            |x, y| image.get_pixel(x, y).0,
            bounds,
            scale,
        );
        measured.push(format!("{name} {differing} (longest run {run})"));
        if run < VISIBLE_RUN {
            failures.push(format!(
                "{name}: the two options differ in {differing} pixels, the longest run {run}, \
                 drawn as {lines:?}"
            ));
        }
    }
    if !failures.is_empty() {
        return Err(failures.join("; ").into());
    }
    log::info!(
        "Option pairs that shaping could hide look different (differing pixels: {}).",
        measured.join(", ")
    );
    Ok(())
}

/// Differing pixels between the two rows' label areas, inset past the
/// choice indicator and the row's edges, and the longest horizontal run.
fn differing(
    (width, image_height): (u32, u32),
    pixel: impl Fn(u32, u32) -> [u8; 4],
    [first, second]: [Bounds<Pixels>; 2],
    scale: f32,
) -> (usize, usize) {
    let device = |value: Pixels| (f32::from(value) * scale).round() as u32;
    let left = device(first.origin.x + px(32.));
    let right = device(first.origin.x + first.size.width - px(4.));
    let height = device(first.size.height.min(second.size.height) - px(4.));
    let (top, other) = (
        device(first.origin.y + px(2.)),
        device(second.origin.y + px(2.)),
    );
    let (mut count, mut longest) = (0, 0);
    for y in 0..height {
        let mut run = 0;
        for x in left..right.min(width) {
            if top + y < image_height
                && other + y < image_height
                && pixel(x, top + y) != pixel(x, other + y)
            {
                count += 1;
                run += 1;
                longest = longest.max(run);
            } else {
                run = 0;
            }
        }
    }
    (count, longest)
}

fn asked(labels: [&str; 2]) -> Result<Fixture> {
    let request = QuestionRequest {
        title: Some("Prepared question".into()),
        questions: vec![Question {
            key: "folder".into(),
            text: "Which value should be used?".into(),
            options: labels
                .iter()
                .map(|label| QuestionOption {
                    label: (*label).into(),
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
    let mut fixture = Fixture::with_config(config, size(px(WIDTH), px(760.)), ThemeMode::Light)?;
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
