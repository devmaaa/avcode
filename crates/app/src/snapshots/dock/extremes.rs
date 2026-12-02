//! The worst-case Deck scenes at the smallest window and in both themes.

use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::*;

use super::{press, review_scroll, waiting};
use crate::snapshots::{Fixture, Result, worst};

pub(super) fn reachable_at_the_minimum_height() -> Result<()> {
    let mut failures = Vec::new();
    for width in [670., 1080.] {
        for scene in [
            "break-max-agents",
            "break-max-well",
            "break-worst-deck",
            "break-worst-agents",
            "break-worst-child",
            "break-worst-well",
            "break-one-question",
            "break-one-agents",
            "break-one-child",
        ] {
            let result = worst::prepared_scene(scene, size(px(width), px(440.)), ThemeMode::Light)
                .and_then(|mut fixture| check_visible_card(&mut fixture));
            if let Err(error) = result {
                failures.push(format!("{scene} at {width} × 440: {error}"));
            }
        }
    }
    if !failures.is_empty() {
        return Err(failures.join("\n").into());
    }
    let mut ordinary = worst::prepared_scene(
        "break-worst-launch",
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    if !ordinary.window(|window, _| {
        window
            .try_find("permission-allow")
            .is_some_and(|button| button.disabled() != Some(true))
            && window.try_find("delegation-assignment-preview").is_none()
    })? {
        return Err("an ordinary assignment that fits still asked to be opened".into());
    }
    Ok(())
}

pub(super) fn scrollbars_and_control_focus() -> Result<()> {
    let mut failures = Vec::new();
    for theme in [ThemeMode::Light, ThemeMode::Dark] {
        let dimensions = size(px(670.), px(440.));
        for (name, card, scroller) in [
            (
                "break-worst-launch-open",
                "permission-decision",
                "permission-review-scrollbox",
            ),
            (
                "break-worst-question",
                "question-decision",
                "question-scrollbox",
            ),
            ("break-worst-shelf", "harness-shelf", "reasoning-meter"),
        ] {
            let result = (|| {
                let mut fixture = worst::prepared_scene(name, dimensions, theme)?;
                if card == "harness-shelf" {
                    fixture.update(|view, window, cx| view.snapshot_focus_shelf(window, cx))?;
                    press(&mut fixture, &["down"])?;
                } else {
                    press(&mut fixture, &["cmd-shift-a"])?;
                }
                check_card(&mut fixture, card)?;
                check_scrollbar(&mut fixture, scroller)
            })();
            if let Err(error) = result {
                failures.push(format!("{name} {theme:?}: {error}"));
            }
        }
        if let Err(error) = tall_tool(dimensions, theme) {
            failures.push(format!("tool review {theme:?}: {error}"));
        }
    }
    if !failures.is_empty() {
        return Err(failures.join("\n").into());
    }
    Ok(())
}

fn tall_tool(dimensions: Size<Pixels>, theme: ThemeMode) -> Result<()> {
    let mut fixture = Fixture::with_config(review_scroll::configured(), dimensions, theme)?;
    fixture.start("scroll-review", None)?;
    waiting(&mut fixture)?;
    let id = super::deck::first(&mut fixture)?;
    fixture.click("permission-expand-target")?;
    fixture.permission_ready()?;
    check_card(&mut fixture, "permission-decision")?;
    if fixture.window(|window, _| window.find("permission-allow").disabled())? != Some(true) {
        return Err("the tall tool input could be allowed before it was scrolled".into());
    }
    check_scrollbar(&mut fixture, "permission-review-scrollbox")?;
    fixture.permission_ready()?;
    press(&mut fixture, &["cmd-1"])?;
    if !fixture.read(|view| view.snapshot_permission_sent(&id)) {
        return Err("the opened tool input could not be allowed at the minimum height".into());
    }
    Ok(())
}

fn check_card(fixture: &mut Fixture, card: &'static str) -> Result<()> {
    let (bounds, title) = fixture.window(|window, _| {
        (
            window.find(card).bounds(),
            window.find("title-bar-main").bounds(),
        )
    })?;
    if bounds.top() < title.bottom() {
        return Err(format!("{card} covered the title row").into());
    }
    let picture = Picture::capture(fixture)?;
    if focus_outline(&picture, bounds) {
        return Err(format!("{card} drew a keyboard focus outline around the full card").into());
    }
    Ok(())
}

pub(super) fn the_pager_shows_keyboard_focus() -> Result<()> {
    for theme in [ThemeMode::Light, ThemeMode::Dark] {
        let mut fixture = Fixture::new("permission", 0., size(px(1080.), px(760.)), theme)?;
        waiting(&mut fixture)?;
        let second = super::add_request(&mut fixture, "next", "pwd")?;
        fixture.permission_ready()?;
        let pager = "permission-next";
        let bounds = fixture.window(|window, _| window.find(pager).bounds())?;
        if focus_outline(&Picture::capture(&mut fixture)?, bounds) {
            return Err("the pager drew a focus outline before keyboard focus".into());
        }
        press(&mut fixture, &["cmd-shift-a"])?;
        for _ in 0..18 {
            if fixture.window(|window, _| window.find(pager).focused())? == Some(true) {
                break;
            }
            press(&mut fixture, &["tab"])?;
        }
        if fixture.window(|window, _| window.find(pager).focused())? != Some(true) {
            return Err("Tab could not focus the pager".into());
        }
        let bounds = fixture.window(|window, _| window.find(pager).bounds())?;
        if !focus_outline(&Picture::capture(&mut fixture)?, bounds) {
            return Err(format!("the focused pager drew no {theme:?} focus outline").into());
        }
        check_card(&mut fixture, "permission-decision")?;
        press(&mut fixture, &["space"])?;
        let expected = crate::composer::deck::Card::Decision(
            crate::thread::questions::DecisionId::Permission(second),
        );
        if fixture.read(|view| view.snapshot_deck_front().0) != Some(expected) {
            return Err("Space on the focused pager did not select the next card".into());
        }
    }
    Ok(())
}

fn focus_outline(picture: &Picture, bounds: Bounds<Pixels>) -> bool {
    let x = f32::from(bounds.center().x);
    let y = f32::from(bounds.top());
    (0..=6).any(|offset| {
        picture
            .at(x, y + offset as f32)
            .is_some_and(|[r, g, b]| b > r.saturating_add(50) && b > g.saturating_add(40))
    })
}

fn check_visible_card(fixture: &mut Fixture) -> Result<()> {
    let visible = fixture.window(|window, _| {
        ["permission-decision", "question-decision", "agents-shelf"]
            .into_iter()
            .find(|id| window.try_find(*id).is_some_and(|card| card.visible()))
    })?;
    if let Some(card) = visible {
        check_card(fixture, card)?;
    }
    Ok(())
}

fn check_scrollbar(fixture: &mut Fixture, element: &'static str) -> Result<()> {
    fixture.window(|window, cx| window.hover("title-bar-main", cx))?;
    let bounds = fixture.window(|window, _| window.find(element).bounds())?;
    if thumb_pixels(&Picture::capture(fixture)?, bounds) < 8 {
        return Err(format!("{element} overflowed without a visible scrollbar").into());
    }
    fixture.window(|window, cx| {
        window.scroll(
            element,
            ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
            cx,
        );
    })?;
    fixture.frame()?;
    let after_bounds = fixture.window(|window, _| window.find(element).bounds())?;
    if thumb_pixels(&Picture::capture(fixture)?, after_bounds) < 8 {
        return Err(format!("{element} lost its scrollbar after scrolling").into());
    }
    Ok(())
}

pub(super) fn failed_turn_marks_the_failure() -> Result<()> {
    let mut fixture = worst::prepared_scene(
        "break-failed-deck",
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    let (label, bounds) = fixture.window(|window, _| {
        let status = window.find("turn-state");
        (status.label().map(str::to_owned), status.bounds())
    })?;
    if label.as_deref() != Some("Turn failed") {
        return Err(format!("the failed turn's status was {label:?}").into());
    }
    let picture = Picture::capture(&mut fixture)?;
    let left = f32::from(bounds.left());
    let center = f32::from(bounds.center().y);
    let failure_mark = (0..14).any(|x| {
        (-6..=6).any(|y| {
            picture
                .at(left + x as f32, center + y as f32)
                .is_some_and(|[r, g, b]| r > g.saturating_add(50) && r > b.saturating_add(50))
        })
    });
    if !failure_mark {
        return Err("the failed turn's status lacked the red failure mark".into());
    }
    Ok(())
}

fn thumb_pixels(picture: &Picture, bounds: Bounds<Pixels>) -> usize {
    let right = f32::from(bounds.right());
    let top = f32::from(bounds.top());
    let height = f32::from(bounds.size.height) as usize;
    (4..height.saturating_sub(4))
        .filter(|&y| {
            let y = top + y as f32;
            picture
                .at(right - 5., y)
                .zip(picture.at(right - 1., y))
                .is_some_and(|(thumb, background)| {
                    thumb
                        .iter()
                        .zip(background)
                        .all(|(&ink, base)| ink.abs_diff(base) >= 11)
                })
        })
        .count()
}

struct Picture {
    width: u32,
    height: u32,
    scale: f32,
    pixels: Vec<u8>,
}

impl Picture {
    fn capture(fixture: &mut Fixture) -> Result<Self> {
        let width = fixture.window(|window, _| window.viewport_size().width)?;
        let image = fixture.cx.capture_screenshot(fixture.window.into())?;
        Ok(Self {
            width: image.width(),
            height: image.height(),
            scale: image.width() as f32 / f32::from(width),
            pixels: image.into_raw(),
        })
    }

    fn at(&self, x: f32, y: f32) -> Option<[u8; 3]> {
        let (x, y) = ((x * self.scale) as u32, (y * self.scale) as u32);
        if x >= self.width || y >= self.height {
            return None;
        }
        let index = ((y * self.width + x) * 4) as usize;
        self.pixels.get(index..index + 3)?.try_into().ok()
    }
}
