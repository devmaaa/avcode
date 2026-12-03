//! Checks of the Recessed Well, the sidebar's tree and the title row.

use avcode_events::ThreadId;
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, px, size};

use super::{cohort, demo, first_item, many};
use crate::snapshots::{Fixture, Result};

/// The tree part's rules that need no eyes: the two top bars are one
/// height over one seam, the well's body stops at 288 and scrolls, a long
/// cohort draws only the rows in its window, and a parent row and the
/// title row's crumb lead back up the tree.
pub(in crate::snapshots) fn check() -> Result<()> {
    top_bars()?;
    body_cap()?;
    window_of_rows()?;
    tree_navigation()?;
    super::parity::check()?;
    super::sources::check()?;
    super::cost::check()?;
    super::scrollbars::check()?;
    log::info!("recessed well and tree checks passed");
    Ok(())
}

fn body_height(fixture: &mut Fixture) -> Result<f32> {
    let key = first_item(fixture)?;
    fixture.window(|window, _| {
        window
            .try_find(("recessed-well-body", key))
            .map(|body| f32::from(body.bounds().size.height))
            .ok_or_else(|| "the well has no body".into())
    })?
}

fn body_cap() -> Result<()> {
    let dimensions = size(px(1280.), px(900.));
    let mut four = cohort(&demo(), dimensions, ThemeMode::Light)?;
    let short = body_height(&mut four)?;
    // Four rows of 36, three gaps of 2, padding 5 above and below.
    if (short - 160.).abs() > 0.5 {
        return Err(format!("a well of four is {short} high, not 160").into());
    }
    let mut eighteen = cohort(&many(18), dimensions, ThemeMode::Dark)?;
    let long = body_height(&mut eighteen)?;
    if (long - 288.).abs() > 0.5 {
        return Err(format!("a well of eighteen is {long} high, not capped at 288").into());
    }
    Ok(())
}

fn window_of_rows() -> Result<()> {
    let mut fixture = cohort(&many(200), size(px(1280.), px(900.)), ThemeMode::Light)?;
    let drawn = fixture.window(|window, _| {
        (0..400_usize)
            .filter(|&item| window.try_find(("open-delegation", item)).is_some())
            .count()
    })?;
    if drawn == 0 || drawn > 14 {
        return Err(format!("a well of 200 drew {drawn} rows; its window holds about 10").into());
    }
    Ok(())
}

fn top_bars() -> Result<()> {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let mut fixture = cohort(&demo(), size(px(1280.), px(860.)), mode)?;
        let (sidebar, main) = fixture.window(|window, _| {
            let bounds = |id: &'static str| window.try_find(id).map(|bar| bar.bounds());
            (bounds("title-bar-sidebar"), bounds("title-bar-main"))
        })?;
        let (Some(sidebar), Some(main)) = (sidebar, main) else {
            return Err("a top bar is missing".into());
        };
        let tall = |height: gpui_kit::Pixels| (f32::from(height) - 44.).abs() < 0.5;
        if !tall(sidebar.size.height) || !tall(main.size.height) {
            return Err(format!(
                "the top bars are {:?} and {:?} high, not 44",
                sidebar.size.height, main.size.height
            )
            .into());
        }
        if sidebar.origin.y != main.origin.y || sidebar.bottom() != main.bottom() {
            return Err("the top bars' seams do not meet in one line".into());
        }
    }
    Ok(())
}

fn named(name: String) -> ElementId {
    ElementId::Name(name.into())
}

fn active(fixture: &mut Fixture) -> Option<ThreadId> {
    fixture.read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
}

fn child_rows(fixture: &mut Fixture) -> Result<usize> {
    fixture.window(|window, _| {
        (0..4)
            .filter(|index| {
                window
                    .try_find(named(format!("sidebar-well-child-{index}")))
                    .is_some()
            })
            .count()
    })
}

/// From a child, the parent row goes back up; on the parent it folds the
/// children; the title row's Parent crumb goes back up too.
fn tree_navigation() -> Result<()> {
    let mut fixture = cohort(&demo(), size(px(1280.), px(860.)), ThemeMode::Light)?;
    let parent = active(&mut fixture).ok_or("no parent thread")?;
    let row = named(format!("sidebar-{parent}"));
    fixture.click("sidebar-well-child-1")?;
    fixture.frame()?;
    if active(&mut fixture).as_ref() != Some(&ThreadId::new("well-child-1")) {
        return Err("a child row did not open its thread".into());
    }
    fixture.click("title-parent")?;
    fixture.frame()?;
    if active(&mut fixture).as_ref() != Some(&parent) {
        return Err("the title row's Parent crumb did not go back up".into());
    }
    fixture.click("sidebar-well-child-2")?;
    fixture.frame()?;
    fixture.click(row.clone())?;
    fixture.frame()?;
    if active(&mut fixture).as_ref() != Some(&parent) || child_rows(&mut fixture)? != 4 {
        return Err("the parent row did not go back up with its children shown".into());
    }
    fixture.click(row.clone())?;
    fixture.frame()?;
    if child_rows(&mut fixture)? != 0 || active(&mut fixture).as_ref() != Some(&parent) {
        return Err("the parent row did not fold its children while open".into());
    }
    fixture.click(row.clone())?;
    fixture.frame()?;
    if child_rows(&mut fixture)? != 4 {
        return Err("the parent row did not show its children again".into());
    }
    Ok(())
}
