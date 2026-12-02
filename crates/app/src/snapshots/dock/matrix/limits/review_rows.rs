//! A request whose input is one line of up to the engine's largest size
//! opens and scrolls without laying out more than the rows on screen.

use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::*;

use crate::snapshots::{Fixture, Result};

/// One frame at 60 Hz.
const FRAME: Duration = Duration::from_micros(16_700);

const BODY: &str = "permission-review-scrollbox";
const FRAME_SAMPLES: usize = 48;

pub(super) fn review_contract(scene: &str, dimensions: Size<Pixels>) -> Result<()> {
    use component::ThemeMode;

    let mut fixture = super::prepared(scene, dimensions, ThemeMode::Light)?;
    open(&mut fixture)?;
    super::super::stable(&mut fixture)?;
    let allow = super::choice(&mut fixture, super::Choice::AllowOnce)?;
    let bytes = super::TOOL_TEXT - serde_json::json!({ "command": "" }).to_string().len();
    let source = super::repeat_to("printf replay-step-entry; ", bytes);
    assert_size(&mut fixture, bytes)?;
    fixture.click("permission-copy-all")?;
    assert_clipboard(&mut fixture, &source)?;
    selection(&mut fixture, &source, "ASCII")?;

    let end = |fixture: &mut Fixture| {
        fixture.window(|window, cx| window.press("end", cx))?;
        fixture.permission_ready()?;
        allowed(fixture, &allow, true)
    };
    // Pointer selection focused the scroll viewport. Use the actual End
    // key after returning to the top rather than set the handle directly.
    scroll(&mut fixture, 10_000_000.)?;
    fixture.frame()?;
    end(&mut fixture)?;
    for dimensions in [size(px(1280.), px(800.)), size(px(750.), px(520.))] {
        fixture.window(|window, cx| {
            window.resize(dimensions);
            window.bounds_changed(cx);
        })?;
        fixture.permission_ready()?;
        allowed(&mut fixture, &allow, false)?;
        end(&mut fixture)?;
    }
    fixture.update(|_, _, cx| crate::theme::install(ThemeMode::Dark, cx))?;
    fixture.permission_ready()?;
    allowed(&mut fixture, &allow, false)?;
    end(&mut fixture)?;
    fixture.update(|_, _, cx| {
        component::Theme::update(cx, |theme| theme.mono_font_family = "Helvetica".into());
    })?;
    fixture.permission_ready()?;
    allowed(&mut fixture, &allow, false)?;
    end(&mut fixture)?;
    log::info!(
        "Permission review next-layout check passed after two resizes, theme and font changes."
    );
    Ok(())
}

fn allowed(fixture: &mut Fixture, id: &str, expected: bool) -> Result<()> {
    let disabled = fixture.window(|window, _| window.find(id.to_owned()).disabled())?;
    if (disabled != Some(true)) != expected {
        return Err(format!("expected Allow enabled={expected}, disabled={disabled:?}").into());
    }
    Ok(())
}

fn assert_size(fixture: &mut Fixture, bytes: usize) -> Result<()> {
    let label = fixture
        .window(|window, _| {
            window
                .try_find("permission-review-size")
                .and_then(|note| note.label().map(str::to_owned))
        })?
        .ok_or("the expanded review does not state its size")?;
    let (rows, count) = label
        .split_once(" rows · ")
        .ok_or("the review does not state its row count")?;
    let count = count
        .strip_suffix(" bytes")
        .ok_or("the review does not state its byte count")?;
    if rows.replace(',', "").parse::<usize>()? < 1000
        || count.replace(',', "").parse::<usize>()? != bytes
    {
        return Err("the expanded review reported the wrong size".into());
    }
    Ok(())
}

fn assert_clipboard(fixture: &mut Fixture, expected: &str) -> Result<()> {
    let actual = fixture.window(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))?;
    if actual.as_deref() != Some(expected) {
        return Err(format!(
            "copied {} bytes, expected {}",
            actual.as_ref().map_or(0, String::len),
            expected.len()
        )
        .into());
    }
    Ok(())
}

fn selection(fixture: &mut Fixture, source: &str, script: &str) -> Result<()> {
    let (start, outside, before) = fixture.window(|window, cx| {
        let area = window.find("permission-details").bounds();
        let viewport = window.find(BODY).bounds();
        let start = point(area.left() + px(1.), area.top() + px(6.));
        let outside = point(area.right() - px(1.), viewport.bottom() + px(50.));
        window.dispatch_event(
            MouseDownEvent {
                button: MouseButton::Left,
                position: start,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        (start, outside, area.top())
    })?;
    let mut frames = Vec::new();
    for _ in 0..FRAME_SAMPLES {
        fixture.window(|window, cx| {
            window.dispatch_event(
                MouseMoveEvent {
                    position: outside,
                    pressed_button: Some(MouseButton::Left),
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
        })?;
        frames.push(fixture.frame()?);
    }
    let after = fixture.window(|window, _| window.find("permission-details").bounds().top())?;
    if before - after < px(200.) {
        return Err(format!(
            "drag selection from {start:?} did not autoscroll: {before:?} to {after:?}"
        )
        .into());
    }
    times(&format!("{script} selecting"), &mut frames)?;
    fixture.window(|window, cx| window.press("end", cx))?;
    fixture.frame()?;
    fixture.window(|window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("before selection copy".into()));
        window.dispatch_event(
            MouseUpEvent {
                button: MouseButton::Left,
                position: outside,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        window.press("cmd-c", cx);
    })?;
    assert_clipboard(fixture, source)
}

fn scroll(fixture: &mut Fixture, delta: f32) -> Result<()> {
    fixture.window(|window, cx| {
        window.scroll(BODY, ScrollDelta::Pixels(point(px(0.), px(delta))), cx);
    })
}

fn times(action: &str, frames: &mut [Duration]) -> Result<()> {
    frames.sort_unstable();
    let p95 = frames[frames.len() * 95 / 100];
    let worst = frames.last().copied().unwrap_or_default();
    log::info!(
        "1 MiB permission review {action}: {} frames, p95 {p95:?}, max {worst:?}",
        frames.len()
    );
    // The release budget is also useful when the debug build meets it.
    if !cfg!(debug_assertions) && (p95 >= Duration::from_micros(8_300) || worst > FRAME) {
        return Err(format!("{action} exceeded the frame budget").into());
    }
    Ok(())
}

/// A command of `bytes` bytes of JSON on one line, without a line break.
pub(super) fn one_line(bytes: usize) -> String {
    let envelope = serde_json::json!({ "command": "" }).to_string().len();
    let command = super::repeat_to("printf replay-step-entry; ", bytes - envelope);
    serde_json::json!({ "command": command }).to_string()
}

/// Opens the folded review and returns how long its first frame took.
pub(super) fn open(fixture: &mut Fixture) -> Result<Duration> {
    let folded = fixture.window(|window, _| {
        window
            .try_find("permission-expand-target")
            .is_some_and(|button| button.expanded() == Some(false))
    })?;
    if !folded {
        return Err("a one-line input of this size was not folded".into());
    }
    crate::composer::permission_card::take_visited_rows();
    // The harness's click draws frames of its own before it dispatches;
    // the frame that follows the click is the one opening costs.
    fixture.click("permission-expand-target")?;
    let started = Instant::now();
    fixture.frame()?;
    let opening = started.elapsed();
    fixture.permission_ready()?;
    Ok(opening)
}

/// Opening took `opening`; each scroll step through the open review draws
/// only the rows on screen and a margin, and the review's end is reached.
pub(super) fn responsive(fixture: &mut Fixture, scene: &str, opening: Duration) -> Result<()> {
    let visible = fixture.window(|window, _| {
        window
            .try_find("permission-review-scrollbox")
            .map(|node| node.bounds().size.height)
    })?;
    let visible = visible.ok_or("the opened review has no scroll box")?;
    let typography = crate::theme::scale::typography::CODE_SMALL;
    let line = typography
        .line_height
        .min(crate::theme::scale::typography::BODY.line_height);
    // The rows a viewport can show, the margin on each side, and one more
    // row cut at each edge.
    let budget = (visible / line).ceil() as usize + 2 * 8 + 2;
    crate::composer::permission_card::take_visited_rows();
    let mut slowest = Duration::ZERO;
    let mut most = 0;
    let mut frames = Vec::new();
    for step in 0..FRAME_SAMPLES {
        let delta = if step < FRAME_SAMPLES * 2 / 3 {
            -240.
        } else {
            120.
        };
        fixture.window(|window, cx| {
            window.scroll(
                "permission-review-scrollbox",
                ScrollDelta::Pixels(point(px(0.), px(delta))),
                cx,
            );
        })?;
        let frame = fixture.frame()?;
        slowest = slowest.max(frame);
        frames.push(frame);
        most = most.max(crate::composer::permission_card::take_visited_rows());
    }
    log::info!(
        "{scene}: opening {opening:?}, slowest scroll step {slowest:?}, at most {most} review rows visited in one layout pass (budget {budget})"
    );
    if scene != "limit-input-line-16k" {
        times(&format!("{scene} scrolling"), &mut frames)?;
    }
    if most == 0 || most > budget {
        return Err(
            format!("a layout pass visited {most} review rows; the screen holds {budget}").into(),
        );
    }
    if !cfg!(debug_assertions) && (opening > FRAME || slowest > FRAME) {
        return Err(format!("opening took {opening:?} and a scroll step {slowest:?}").into());
    }
    Ok(())
}

pub(in crate::snapshots) fn measure_unicode(
    fixture: &mut Fixture,
    source: &str,
    name: &str,
) -> Result<()> {
    let opening = open(fixture)?;
    responsive(fixture, name, opening)?;
    scroll(fixture, 10_000_000.)?;
    fixture.frame()?;
    selection(fixture, source, name)
}
