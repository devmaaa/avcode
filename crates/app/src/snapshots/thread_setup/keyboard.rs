//! Drives thread setup and mode controls with the keyboard off-screen.

use avcode_engine::EngineConfig;
use avcode_events::{DriverSpec, PermissionMode};
use gpui_kit::component::ThemeMode;
use gpui_kit::size;
use gpui_kit::test::TestWindowExt as _;

use super::{Fixture, Result, Scene, installed, send_discovery};
use crate::theme;

pub(in crate::snapshots) fn keyboard() -> Result<()> {
    let mut fixture = Fixture::with_config(
        EngineConfig::default().script_delay_factor(0.0),
        size(theme::MIN_WIDTH, theme::MIN_HEIGHT),
        ThemeMode::Dark,
    )?;
    keys(&mut fixture, &["cmd-n"])?;
    draft_focused(&mut fixture)?;
    fixture.wait("a demo draft ready to send", |view| {
        view.new_thread_draft()
            .is_some_and(|draft| matches!(draft.driver, Some(DriverSpec::Scripted { .. })))
    })?;
    keys(
        &mut fixture,
        // The bar after the editor: folder, then permission mode.
        &["tab", "tab", "enter", "down", "down", "down", "enter"],
    )?;
    fixture.wait("Accept edits in the draft", |view| {
        view.new_thread_draft()
            .is_some_and(|draft| draft.mode == PermissionMode::AcceptEdits)
    })?;
    keys(&mut fixture, &["cmd-n"])?;
    draft_focused(&mut fixture)?;
    fixture.prompt("Review the replay checks.")?;
    fixture.wait(
        "thread and turn to start from the keyboard",
        super::super::scenes::ended,
    )?;
    keys(&mut fixture, &["tab"])?;
    focused(&mut fixture, "thread-permission-mode")?;
    keys(&mut fixture, &["enter", "down", "escape"])?;
    focused(&mut fixture, "thread-permission-mode")?;
    keys(&mut fixture, &["enter", "down", "enter"])?;
    fixture.wait("Read only to take effect", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().mode().effective == PermissionMode::ReadOnly)
    })?;
    keys(&mut fixture, &["enter", "tab"])?;
    if fixture.window(|window, _| {
        window
            .try_find("mode-shelf")
            .is_some_and(|shelf| shelf.visible())
    })? {
        return Err("Tab left the permission mode shelf open".into());
    }
    fixture.click("thread-permission-mode")?;
    keys(&mut fixture, &["shift-tab"])?;
    if !fixture.update(|view, window, cx| view.snapshot_composer_focused(window, cx))? {
        return Err("Shift+Tab did not return from the mode menu to the composer".into());
    }

    let mut discovered =
        Scene::Installed.fixture(size(theme::MIN_WIDTH, theme::MIN_HEIGHT), ThemeMode::Light)?;
    send_discovery(&mut discovered, installed())?;
    keys(&mut discovered, &["cmd-n"])?;
    draft_focused(&mut discovered)?;
    discovered.wait("an available default harness", |view| {
        view.new_thread_draft()
            .is_some_and(|draft| draft.driver == Some(DriverSpec::Claude))
    })?;
    log::info!("Keyboard controls passed at the minimum window size");
    Ok(())
}

pub(super) fn keys(fixture: &mut Fixture, keys: &[&str]) -> Result<()> {
    for key in keys {
        fixture.window(|window, cx| window.press(key, cx))?;
        fixture.frame()?;
    }
    Ok(())
}

fn focused(fixture: &mut Fixture, id: &'static str) -> Result<()> {
    if fixture.window(|window, _| {
        window
            .try_find(id)
            .is_some_and(|node| node.visible() && node.focused() == Some(true))
    })? {
        Ok(())
    } else {
        Err(format!("the keyboard did not reach the visible {id} control").into())
    }
}

fn draft_focused(fixture: &mut Fixture) -> Result<()> {
    let view = fixture.view.clone();
    if fixture.window(|window, cx| view.read(cx).snapshot_draft_focused(window, cx))? {
        Ok(())
    } else {
        Err("the first-message field did not receive keyboard focus".into())
    }
}
