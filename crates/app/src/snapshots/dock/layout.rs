//! The floating dock's layout off-screen: the thread's padding by the
//! dock's state, no change to the thread when a shelf opens over it, and
//! the front card's choices whole on a narrow window.

use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Bounds, ListOffset, Pixels, ScrollDelta, point, px, size};

use super::{add_request, press, waiting};
use crate::snapshots::{Fixture, Result, scenes};

/// The padding over the measured dock: clearance alone, the tucked bar, or
/// the open deck. A shelf adds nothing.
pub(super) fn padding_by_state() -> Result<()> {
    let mut fixture = Fixture::new(
        "permission",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    fixture.frame()?;
    over_dock(&mut fixture, 15., "the composer alone")?;
    waiting(&mut fixture)?;
    let deck_clearance = fixture.window(|window, _| {
        window.find("composer-editor").bounds().top() - window.find("decision-deck").bounds().top()
            + px(15.)
    })?;
    over_dock(&mut fixture, f32::from(deck_clearance), "the open deck")?;
    let before = stream(&mut fixture)?;
    fixture.click("thread-permission-mode")?;
    fixture.frame()?;
    fixture.frame()?;
    over_dock(
        &mut fixture,
        f32::from(deck_clearance),
        "a shelf over the deck",
    )?;
    if stream(&mut fixture)? != before {
        return Err("opening a shelf moved the thread".into());
    }
    press(&mut fixture, &["escape"])?;
    fixture.click("deck-tuck")?;
    over_dock(&mut fixture, 45., "the tucked bar")?;
    let tucked = stream(&mut fixture)?;
    fixture.click("thread-permission-mode")?;
    fixture.frame()?;
    if stream(&mut fixture)? != tucked {
        return Err("opening a shelf changed the tucked deck's clearance".into());
    }
    press(&mut fixture, &["escape"])?;
    if stream(&mut fixture)? != tucked
        || !fixture
            .read(crate::view::WorkspaceView::snapshot_deck_front)
            .1
    {
        return Err("closing a shelf lost the tucked preference".into());
    }
    // No request: a shelf still moves nothing.
    let mut quiet = Fixture::new(
        "markdown-tour",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Dark,
    )?;
    quiet.prompt("Summarize the notes.")?;
    quiet.wait("the turn to end", scenes::ended)?;
    quiet.frame()?;
    quiet.window(|window, cx| {
        window.scroll(
            "conversation",
            ScrollDelta::Pixels(point(px(0.), px(270.))),
            cx,
        );
    })?;
    quiet.frame()?;
    let before = stream(&mut quiet)?;
    for trigger in ["thread-model", "thread-permission-mode"] {
        quiet.click(trigger)?;
        quiet.frame()?;
        quiet.frame()?;
        over_dock(&mut quiet, 15., "a shelf over the composer")?;
        if stream(&mut quiet)? != before {
            return Err(format!("opening {trigger} moved the thread").into());
        }
    }
    log::info!("The thread's padding follows the dock and never a shelf");
    Ok(())
}

/// What the thread keeps over the measured dock is `expected`.
fn over_dock(fixture: &mut Fixture, expected: f32, label: &str) -> Result<()> {
    fixture.frame()?;
    let padding = fixture.read(crate::view::WorkspaceView::snapshot_thread_padding);
    let dock = fixture.read(crate::view::WorkspaceView::snapshot_dock_height);
    match (padding, dock) {
        (Some(padding), Some(dock)) if (padding - dock - px(expected)).abs() < px(0.5) => Ok(()),
        _ => Err(format!(
            "{label}: padding {padding:?} over dock {dock:?}, expected {expected} more"
        )
        .into()),
    }
}

/// The thread's scroll area and its padding.
fn stream(fixture: &mut Fixture) -> Result<(Bounds<Pixels>, Option<Pixels>, Option<ListOffset>)> {
    let bounds = fixture
        .window(|window, _| window.try_find("conversation").map(|node| node.bounds()))?
        .ok_or("no conversation")?;
    let padding = fixture.read(crate::view::WorkspaceView::snapshot_thread_padding);
    let offset = fixture.read(|view| view.active_tab().map(|tab| tab.list.logical_scroll_top()));
    Ok((bounds, padding, offset))
}

/// At 420 points the front card drops its key caps and Reject stays whole
/// inside it.
pub(super) fn narrow_card() -> Result<()> {
    let mut fixture = Fixture::new("permission", 0., size(px(420.), px(760.)), ThemeMode::Light)?;
    waiting(&mut fixture)?;
    let inside = fixture.window(|window, _| {
        let (Some(reject), Some(card)) = (
            window.try_find("permission-reject"),
            window.try_find("permission-decision"),
        ) else {
            return false;
        };
        let (reject, card) = (reject.bounds(), card.bounds());
        reject.size.width > px(20.)
            && reject.origin.x >= card.origin.x
            && reject.origin.x + reject.size.width <= card.origin.x + card.size.width
    })?;
    if !inside {
        return Err("Reject was cut by the front card at 420 points".into());
    }
    log::info!("Reject stays whole at 420 points");
    Ok(())
}

pub(super) fn composer_and_choices_match_the_handoff() -> Result<()> {
    for theme in [ThemeMode::Light, ThemeMode::Dark] {
        let mut fixture = Fixture::new("permission", 0., size(px(1080.), px(760.)), theme)?;
        waiting(&mut fixture)?;
        let (composer, allow) = fixture.window(|window, _| {
            (
                window.find("composer-editor").bounds(),
                window.find("permission-allow").bounds(),
            )
        })?;
        if composer.size.width != px(720.) || allow.size.height != px(29.) {
            return Err(format!(
                "{theme:?}: expected a 720-point dock and 29-point choice, saw {:?} and {:?}",
                composer.size.width, allow.size.height
            )
            .into());
        }
        if composer.size.height >= px(100.) {
            return Err(
                format!("{theme:?}: the empty composer used two lines: {composer:?}").into(),
            );
        }
    }
    Ok(())
}

pub(super) fn tucked_count_is_only_in_the_bar() -> Result<()> {
    let mut fixture = Fixture::new(
        "permission",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    waiting(&mut fixture)?;
    add_request(&mut fixture, "second", "pwd")?;
    press(&mut fixture, &["escape"])?;
    let (bar, state) = fixture.window(|window, _| {
        (
            window
                .find("deck-tucked")
                .label()
                .unwrap_or_default()
                .to_owned(),
            window
                .find("turn-state")
                .label()
                .unwrap_or_default()
                .to_owned(),
        )
    })?;
    if !bar.contains("2 decisions waiting") || state.contains("2 requests") {
        return Err(format!("the tucked count was duplicated: {bar:?} / {state:?}").into());
    }
    Ok(())
}

pub(super) fn the_grant_choice_points_to_its_scope() -> Result<()> {
    let mut fixture = Fixture::new(
        "permission",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    waiting(&mut fixture)?;
    let (name, tooltip) = fixture.window(|window, _| {
        let grant = window.find("permission-always");
        (
            grant.label().unwrap_or_default().to_owned(),
            grant.description().unwrap_or_default().to_owned(),
        )
    })?;
    if name != "Allow in thread"
        || !tooltip.contains("rule shown in the review")
        || tooltip.contains("review-notes.md")
    {
        return Err(
            format!("the grant choice did not point to its scope: {name:?} / {tooltip:?}").into(),
        );
    }
    Ok(())
}
