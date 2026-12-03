//! The sidebar's list and the Agents shelf show their scroll bar at rest
//! whenever they overflow, so a cut row reads as "more below": a thumb is
//! a run of at least 18 points of its own ink at the list's right edge,
//! with no pointer near it.

use avcode_events::{DriverSpec, EngineEvent, ThreadId, ThreadInfo, ThreadSummary};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Bounds, Pixels, px, size};

use super::parity::{Picture, named};
use super::{CLOCK, cohort, demo, many};
use crate::snapshots::{Fixture, Result};

pub(super) fn check() -> Result<()> {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let mut sidebar = cohort(&demo(), size(px(1080.), px(760.)), mode)?;
        let threads = (0..80u64)
            .map(|index| {
                let mut thread = ThreadSummary::new(
                    ThreadInfo {
                        id: ThreadId::new(format!("more-{index}")),
                        parent: None,
                        driver: DriverSpec::Codex,
                    },
                    format!("Another thread {index}"),
                    CLOCK - index * 3_600_000,
                );
                thread.updated_at_ms = CLOCK - index * 3_600_000;
                EngineEvent::ThreadSummaryChanged { summary: thread }
            })
            .collect();
        sidebar.update(|view, window, cx| view.apply_batch(threads, window, cx))?;
        sidebar.frame()?;
        thumb(&mut sidebar, "thread-rows-area", "the sidebar's list")?;
        let mut shelf = cohort(&many(18), size(px(1080.), px(760.)), mode)?;
        shelf.click("thread-agents")?;
        shelf.frame()?;
        thumb(&mut shelf, "shelf-rows", "the Agents shelf")?;
    }
    Ok(())
}

/// The longest run of pixels down the thumb's line that differ from the
/// list's ground in the margin right of the thumb, where no row reaches.
fn run(picture: &Picture, bounds: Bounds<Pixels>) -> f32 {
    let s = picture.scale;
    // The thumb is 5 wide and 3 in from the edge: its middle line, and the
    // margin between it and the edge.
    let right = f32::from(bounds.origin.x + bounds.size.width);
    let x = (right - 5.5) * s;
    let ground = (right - 1.5) * s;
    let (top, bottom) = (
        f32::from(bounds.origin.y) * s,
        f32::from(bounds.origin.y + bounds.size.height) * s,
    );
    let (mut longest, mut current) = (0., 0.);
    let mut y = top;
    while y < bottom {
        let differs = picture
            .at(x, y)
            .zip(picture.at(ground, y))
            .is_some_and(|(a, b)| a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum::<i32>() > 12);
        current = if differs { current + 1. } else { 0. };
        longest = f32::max(longest, current);
        y += 1.;
    }
    longest / s
}

fn thumb(fixture: &mut Fixture, id: &str, name: &str) -> Result<()> {
    let bounds = fixture
        .window(|window, _| window.try_find(named(id.into())).map(|area| area.bounds()))?
        .ok_or_else(|| format!("{name} is not drawn"))?;
    let picture = Picture::of(fixture)?;
    let run = run(&picture, bounds);
    if run < 18. {
        return Err(format!("{name} overflows with no scroll bar at rest ({run} points)").into());
    }
    Ok(())
}
