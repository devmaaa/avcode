//! The sidebar's own controls by keyboard: New thread, the search well, the
//! list's Needs you and Archive, and Settings in the footer. Each is a tab
//! stop, and each does its job from the keyboard.

use avcode_engine::EngineConfig;
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size};

use super::press;
use crate::snapshots::{Fixture, Result};

pub(in crate::snapshots) fn check() -> Result<()> {
    let mut fixture = Fixture::with_config(
        EngineConfig::default().script_delay_factor(0.0),
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    fixture.start("permission", None)?;
    fixture.prompt("Review the report and the replay checks.")?;
    fixture.wait("a request that needs the person", |view| {
        view.snapshot_attention_count() > 0
    })?;
    fixture.frame()?;
    let label = fixture.window(|window, _| {
        window
            .find("needs-you")
            .label()
            .map(|label| label.to_string())
    })?;
    if !label.is_some_and(|label| label.contains("1 waiting")) {
        return Err("Needs you does not say how many requests wait".into());
    }
    for id in [
        "new-thread",
        "sidebar-search",
        "needs-you",
        "archived-threads",
        "open-settings",
    ] {
        tab_to(&mut fixture, id)?;
    }
    tab_to(&mut fixture, "needs-you")?;
    press(&mut fixture, &["enter"])?;
    if !fixture.window(|window, _| {
        window
            .try_find("attention-requests")
            .is_some_and(|page| page.visible())
    })? {
        return Err("Enter on Needs you did not open the page".into());
    }
    tab_to(&mut fixture, "archived-threads")?;
    press(&mut fixture, &["enter"])?;
    if fixture.window(|window, _| window.try_find("attention-requests").is_some())? {
        return Err("Enter on Archive did not leave Needs you".into());
    }
    tab_to(&mut fixture, "sidebar-search")?;
    press(&mut fixture, &["enter"])?;
    if !fixture.window(|window, _| window.try_find(("switcher-result", 0usize)).is_some())? {
        return Err("Enter on the search well did not open thread search".into());
    }
    press(&mut fixture, &["escape"])?;
    tab_to(&mut fixture, "open-settings")?;
    press(&mut fixture, &["enter"])?;
    if !fixture.window(|window, _| window.try_find("settings-modal-card").is_some())? {
        return Err("Enter on Settings did not open the Settings window".into());
    }
    log::info!("Sidebar controls passed by keyboard");
    Ok(())
}

/// Press Tab until `id` holds focus.
fn tab_to(fixture: &mut Fixture, id: &str) -> Result<()> {
    for _ in 0..80 {
        if fixture.window(|window, _| {
            window
                .try_find(id.to_owned())
                .is_some_and(|node| node.focused() == Some(true))
        })? {
            return Ok(());
        }
        press(fixture, &["tab"])?;
    }
    Err(format!("Tab did not reach {id}").into())
}
