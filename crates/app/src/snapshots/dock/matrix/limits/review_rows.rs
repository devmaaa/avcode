//! A request whose input is one line of up to the engine's largest size
//! opens and scrolls without laying out more than the rows on screen.

use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::*;

use crate::snapshots::{Fixture, Result};

/// One frame at 60 Hz.
const FRAME: Duration = Duration::from_micros(16_700);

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
    crate::composer::permission_card::take_shaped();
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
    crate::composer::permission_card::take_shaped();
    let mut slowest = Duration::ZERO;
    let mut most = 0;
    for step in 0..24 {
        let delta = if step < 16 { -240. } else { 120. };
        fixture.window(|window, cx| {
            window.scroll(
                "permission-review-scrollbox",
                ScrollDelta::Pixels(point(px(0.), px(delta))),
                cx,
            );
        })?;
        let started = Instant::now();
        fixture.frame()?;
        slowest = slowest.max(started.elapsed());
        most = most.max(crate::composer::permission_card::take_shaped());
    }
    log::info!(
        "{scene}: opening {opening:?}, slowest scroll step {slowest:?}, at most {most} rows shaped in one layout pass (budget {budget})"
    );
    if most == 0 || most > budget {
        return Err(
            format!("a layout pass shaped {most} review rows; the screen holds {budget}").into(),
        );
    }
    if !cfg!(debug_assertions) && (opening > FRAME || slowest > FRAME) {
        return Err(format!("opening took {opening:?} and a scroll step {slowest:?}").into());
    }
    Ok(())
}
