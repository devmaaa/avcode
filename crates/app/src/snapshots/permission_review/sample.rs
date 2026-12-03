//! The model of what a person sees (`permission::drawn`) checked against
//! the drawn pictures, for a sample of pairs generated from the look-alike
//! data, on all three surfaces: permission review, question options and
//! resolved answers. Wherever the model says two rows differ, the pixels
//! must differ; and every pair must differ in its pixels or, where the row
//! has one, its note.

use std::time::Duration;

use avcode_engine::{EngineConfig, PermissionDetails, Script};
use avcode_events::{
    PermissionOption, PermissionOptionId, PermissionOptionKind, PermissionTarget, Question,
    QuestionOption, QuestionOutcome, QuestionRequest, ThreadEvent, ToolCall, ToolCallId, ToolKind,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Bounds, Pixels, px, size};

use super::{Fixture, Result};
use crate::permission::drawn;
use crate::permission::value::ValueLine;
use crate::thread::{Item, questions::DecisionId};

const SCRIPT: &str = "drawn-sample";
const WIDTH: f32 = 1080.;
/// Pairs drawn on every surface, in batches that share a fixture.
const PAIRS: usize = 300;
const BATCH: usize = 50;
/// A difference counts when one device-pixel row differs over this run.
const VISIBLE_RUN: usize = 4;

pub(super) struct Picture {
    width: usize,
    height: usize,
    pixels: Vec<[u8; 4]>,
}

#[derive(Default)]
struct Tally {
    surfaces: usize,
    model_differs: usize,
    pixels_differ: usize,
    failures: Vec<String>,
}

pub(super) fn check() -> Result<()> {
    let pairs = drawn::pairs(PAIRS, 0x0808_5eed);
    let mut tally = Tally::default();
    for batch in pairs.chunks(BATCH) {
        permissions(batch, &mut tally)?;
        questions(batch, &mut tally)?;
    }
    if !tally.failures.is_empty() {
        return Err(format!(
            "{} of {} surface pairs failed, first: {:?}",
            tally.failures.len(),
            tally.surfaces,
            &tally.failures[..tally.failures.len().min(8)]
        )
        .into());
    }
    log::info!(
        "Drawn sample passed: {PAIRS} generated pairs on 3 surfaces ({} surface pairs); the model saw a difference in {} and the pixels in {}.",
        tally.surfaces,
        tally.model_differs,
        tally.pixels_differ
    );
    Ok(())
}

impl Tally {
    /// `note` is whether the row's own notes differ, where it has one.
    fn record(
        &mut self,
        surface: &str,
        (a, b): (&str, &str),
        model: bool,
        pictures: (&Picture, &Picture),
        note: bool,
    ) {
        let (count, run) = compare(pictures.0, pictures.1);
        let pixels = run >= VISIBLE_RUN;
        self.surfaces += 1;
        self.model_differs += usize::from(model);
        self.pixels_differ += usize::from(pixels);
        if model && !pixels {
            self.failures.push(format!(
                "{surface}: the model sees {a:?} and {b:?} differ, the pixels do not ({count} pixels, run {run})"
            ));
        }
        if !pixels && !note {
            self.failures
                .push(format!("{surface}: {a:?} and {b:?} draw alike"));
        }
    }
}

pub(super) fn fixture(script: Script) -> Result<Fixture> {
    let mut fixture = Fixture::with_config(
        EngineConfig::default()
            .script_delay_factor(0.)
            .script(SCRIPT, script),
        size(px(WIDTH), px(760.)),
        ThemeMode::Light,
    )?;
    fixture.start(SCRIPT, None)?;
    fixture.prompt("Review the prepared values.")?;
    Ok(fixture)
}

/// Each value its own permission request, refused once captured.
fn permissions(batch: &[(String, String)], tally: &mut Tally) -> Result<()> {
    let values: Vec<&str> = batch
        .iter()
        .flat_map(|(a, b)| [a.as_str(), b.as_str()])
        .collect();
    let options = || {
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
    };
    let mut script = Script::new();
    for (index, value) in values.iter().enumerate() {
        let id = ToolCallId::new(format!("sample-{index}"));
        let mut call = ToolCall::new(id.clone(), "Prepared value", ToolKind::Execute);
        call.raw_input = Some(serde_json::json!({ "command": value }).to_string());
        script = script
            .emit(Duration::ZERO, ThreadEvent::ToolCall(call))
            .ask_permission_with_details(
                Duration::ZERO,
                id,
                options(),
                PermissionDetails {
                    kind: ToolKind::Execute,
                    target: Some(PermissionTarget::CommandLine {
                        command: (*value).into(),
                    }),
                    ..Default::default()
                },
            );
    }
    let mut fixture = fixture(script)?;
    let mut drawn: Vec<(Picture, Option<String>)> = Vec::new();
    for value in &values {
        fixture.wait("the sample permission", |view| {
            view.active_tab().is_some_and(|tab| {
                let Some(DecisionId::Permission(id)) = tab.decisions.order().first() else {
                    return false;
                };
                tab.permission_review(id)
                    .is_some_and(|review| review.details.target == *value)
            })
        })?;
        fixture.permission_ready()?;
        let bounds = fixture.window(|window, _| window.find("permission-details").bounds())?;
        let picture = crop(&mut fixture, bounds, (0., 0., 0., 0.))?;
        let note = fixture.window(|window, _| {
            window
                .try_find("permission-review-confusables")
                .and_then(|node| node.label().map(str::to_owned))
        })?;
        drawn.push((picture, note));
        fixture.click("permission-refuse")?;
        fixture.frame()?;
    }
    for (pair, pictures) in batch.iter().zip(drawn.chunks(2)) {
        let [(a, note_a), (b, note_b)] = pictures else {
            continue;
        };
        let model = drawn::review(&pair.0).0 != drawn::review(&pair.1).0;
        tally.record(
            "review",
            (&pair.0, &pair.1),
            model,
            (a, b),
            note_a != note_b,
        );
    }
    Ok(())
}

/// Each pair asked twice as the two choices of one question: answered with
/// the first, then with the second.
fn questions(batch: &[(String, String)], tally: &mut Tally) -> Result<()> {
    let mut script = Script::new();
    for (a, b) in batch {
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
                                label: label.clone(),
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
    }
    let mut fixture = fixture(script)?;
    let mut answered = 0;
    for (a, b) in batch {
        let mut rows = Vec::new();
        let mut options = None;
        for choice in 0..2 {
            fixture.wait("the sample question", |view| {
                view.active_tab().is_some_and(|tab| {
                    tab.decisions.order().iter().any(|decision| {
                        matches!(decision, DecisionId::Question(id) if view.waiting_question_for_snapshot(&tab.info.id, id))
                    })
                })
            })?;
            fixture.permission_ready()?;
            if choice == 0 {
                let bounds = fixture.window(|window, _| {
                    [0, 1].map(|index| window.find(format!("question-option-0-{index}")).bounds())
                })?;
                options = Some((
                    crop(&mut fixture, bounds[0], (32., 2., 4., 2.))?,
                    crop(&mut fixture, bounds[1], (32., 2., 4., 2.))?,
                ));
            }
            fixture.click(format!("question-option-0-{choice}"))?;
            fixture.frame()?;
            fixture.click("question-send")?;
            answered += 1;
            let mut seq = None;
            fixture.wait("the sample answer", |view| {
                let Some(tab) = view.active_tab() else {
                    return false;
                };
                let thread = tab.copy.borrow();
                let resolved: Vec<_> = thread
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
                seq = (resolved.len() == answered)
                    .then(|| resolved.last().and_then(|&index| thread.item_seq(index)))
                    .flatten();
                seq.is_some()
            })?;
            fixture.frame()?;
            let seq = seq.ok_or("no answered row")?.0 as usize;
            let bounds = fixture.window(|window, _| window.find(("thread-row", seq)).bounds())?;
            rows.push(crop(&mut fixture, bounds, (12., 2., 12., 3.))?);
        }
        // The lines as they reach the screen: the same answer to "which
        // characters have no glyph" as the rows.
        let (together, answers) = models(&mut fixture, a, b)?;
        let model = together[0] != together[1];
        if let Some((first, second)) = &options {
            tally.record("choices", (a, b), model, (first, second), false);
        }
        let model = answers[0] != answers[1];
        tally.record("answer", (a, b), model, (&rows[0], &rows[1]), false);
    }
    Ok(())
}

/// The model of the two values as choices shown together and as answers,
/// as they reach the screen: the same answer to "which characters have no
/// glyph" as the rows.
fn models(fixture: &mut Fixture, a: &str, b: &str) -> Result<(Vec<drawn::Seen>, [drawn::Seen; 2])> {
    fixture.window(|_, cx| {
        let shown =
            |line: &ValueLine| drawn::line(&crate::composer::reviewed_value::on_screen(line, cx));
        let together: Vec<_> = ValueLine::choices([a, b]).iter().map(shown).collect();
        let answers = [a, b].map(|value| shown(&ValueLine::answers([value])[0]));
        (together, answers)
    })
}

pub(super) fn crop(
    fixture: &mut Fixture,
    bounds: Bounds<Pixels>,
    (left, top, right, bottom): (f32, f32, f32, f32),
) -> Result<Picture> {
    let image = fixture.cx.capture_screenshot(fixture.window.into())?;
    let scale = image.width() as f32 / WIDTH;
    let device = |value: Pixels| (f32::from(value) * scale).round() as u32;
    let x0 = device(bounds.left() + px(left)).min(image.width());
    let x1 = device(bounds.right() - px(right))
        .min(image.width())
        .max(x0);
    let y0 = device(bounds.top() + px(top)).min(image.height());
    let y1 = device(bounds.bottom() - px(bottom))
        .min(image.height())
        .max(y0);
    let pixels = (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .map(|(x, y)| image.get_pixel(x, y).0)
        .collect();
    Ok(Picture {
        width: (x1 - x0) as usize,
        height: (y1 - y0) as usize,
        pixels,
    })
}

/// Differing pixels and the longest differing run in one pixel row; a
/// different size differs everywhere.
pub(super) fn compare(a: &Picture, b: &Picture) -> (usize, usize) {
    if (a.width, a.height) != (b.width, b.height) {
        return (usize::MAX, usize::MAX);
    }
    let (mut count, mut longest) = (0, 0);
    for y in 0..a.height {
        let mut run = 0;
        for x in 0..a.width {
            if a.pixels[y * a.width + x] == b.pixels[y * b.width + x] {
                run = 0;
            } else {
                count += 1;
                run += 1;
                longest = longest.max(run);
            }
        }
    }
    (count, longest)
}
