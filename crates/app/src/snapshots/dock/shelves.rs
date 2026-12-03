//! The Constructor Dock's shelves off-screen: one open at a time, each
//! trigger toggling its own, Esc and Tab closing them, the folder shelf only
//! on the New Thread screen, and the bar keeping Send whole when narrow.

use avcode_events::DriverSpec;
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size};

use super::{expect, open_shelf, press};
use crate::composer::dock::shelf::Shelf;
use crate::snapshots::{Fixture, Result, scenes};
use crate::theme;

pub(super) fn check() -> Result<()> {
    let mut fixture = Fixture::new(
        "markdown-tour",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Dark,
    )?;
    fixture.prompt("Summarize the notes.")?;
    fixture.wait("the turn to end", scenes::ended)?;
    let steps: [(&str, Option<Shelf>); 4] = [
        ("thread-permission-mode", Some(Shelf::Mode)),
        ("thread-model", Some(Shelf::Harness)),
        ("thread-permission-mode", Some(Shelf::Mode)),
        ("thread-permission-mode", None),
    ];
    for (trigger, expected) in steps {
        fixture.click(trigger)?;
        fixture.frame()?;
        if open_shelf(&mut fixture) != expected {
            return Err(format!("{trigger} did not leave {expected:?} open alone").into());
        }
    }
    fixture.click("thread-model")?;
    fixture.frame()?;
    expect(
        &mut fixture,
        &["harness-shelf", "model-demos-prepared-balanced"],
        &["mode-shelf"],
        "the thread's harness shelf",
    )?;
    press(&mut fixture, &["escape"])?;
    if open_shelf(&mut fixture).is_some() || !trigger_focused(&mut fixture, "thread-model")? {
        return Err("Esc did not close the shelf and return to its trigger".into());
    }
    new_thread_shelves(&mut fixture)?;
    log::info!("Shelves passed");
    Ok(())
}

pub(super) fn closing_a_thread_discards_its_shelf() -> Result<()> {
    let mut fixture = Fixture::new(
        "markdown-tour",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    let first = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("missing original thread")?;
    fixture.start("permission", None)?;
    fixture.click("thread-permission-mode")?;
    press(&mut fixture, &["down"])?;
    fixture.open(&first)?;
    if open_shelf(&mut fixture).is_some() {
        return Err("switching threads inherited the previous thread's shelf".into());
    }
    Ok(())
}

fn new_thread_shelves(fixture: &mut Fixture) -> Result<()> {
    press(fixture, &["cmd-n"])?;
    let steps: [(&str, Shelf); 3] = [
        ("choose-folder", Shelf::Folder),
        ("new-permission-mode", Shelf::Mode),
        ("new-thread-harness", Shelf::Harness),
    ];
    for (trigger, expected) in steps {
        fixture.click(trigger)?;
        fixture.frame()?;
        if open_shelf(fixture) != Some(expected) {
            return Err(format!("{trigger} did not open {expected:?} alone").into());
        }
    }
    // Left and Right move between the harness tabs; a demo row is chosen
    // and the shelf stays open for the next choice.
    fixture.click("harness-tab-Demos")?;
    fixture.frame()?;
    // The scripts follow the demo models; the filter brings one up.
    fixture.update(|view, window, cx| view.snapshot_focus_shelf(window, cx))?;
    press(fixture, &["t", "o", "o", "l"])?;
    fixture.click("demo-tool-calls")?;
    fixture.frame()?;
    let chosen = fixture.read(|view| {
        view.new_thread_draft().is_some_and(|draft| {
            draft.driver
                == Some(DriverSpec::Scripted {
                    script: "tool-calls".into(),
                })
        })
    });
    if !chosen || open_shelf(fixture) != Some(Shelf::Harness) {
        return Err("choosing a demo on the harness shelf did not take".into());
    }
    // Esc clears the filter before it closes anything.
    press(fixture, &["escape"])?;
    last_row_in_view(fixture)?;
    press(fixture, &["escape"])?;
    if open_shelf(fixture).is_some() || fixture.read(|view| view.new_thread_draft().is_none()) {
        return Err("Esc on a shelf closed the New Thread screen instead of the shelf".into());
    }
    fixture.click("choose-folder")?;
    fixture.frame()?;
    press(fixture, &["escape", "escape"])?;
    if fixture.read(|view| view.new_thread_draft().is_some()) || open_shelf(fixture).is_some() {
        return Err("the folder shelf outlived the New Thread screen".into());
    }
    Ok(())
}

/// The Demos tab lists more rows than the shelf's body holds: the last one
/// starts below the fold, and moving the highlight to it with the keyboard
/// scrolls the list until the row is wholly inside the body.
fn last_row_in_view(fixture: &mut Fixture) -> Result<()> {
    let (count, _) = fixture.read(crate::view::WorkspaceView::snapshot_shelf_highlight);
    let last = fixture.read(|view| view.snapshot_shelf_row_ids()).pop();
    let Some(last) = last else {
        return Err("the Demos tab listed no rows".into());
    };
    let inside = |fixture: &mut Fixture| {
        fixture.window(|window, _| {
            let (Some(row), Some(list)) = (
                window.try_find(last.to_string()),
                window.try_find("harness-models"),
            ) else {
                return false;
            };
            let (row, list) = (row.bounds(), list.bounds());
            row.origin.y >= list.origin.y
                && row.origin.y + row.size.height <= list.origin.y + list.size.height
        })
    };
    if inside(fixture)? {
        return Err(format!("{last} was not below the fold; the check needs a longer list").into());
    }
    fixture.update(|view, window, cx| view.snapshot_focus_shelf(window, cx))?;
    for _ in 0..count {
        let (_, highlighted) = fixture.read(crate::view::WorkspaceView::snapshot_shelf_highlight);
        if highlighted.as_ref() == Some(&last) {
            break;
        }
        press(fixture, &["down"])?;
    }
    fixture.frame()?;
    let (_, highlighted) = fixture.read(crate::view::WorkspaceView::snapshot_shelf_highlight);
    if highlighted.as_ref() != Some(&last) {
        return Err(format!("Down did not reach {last}: {highlighted:?}").into());
    }
    if !inside(fixture)? {
        return Err(format!("{last} stayed cut by the shelf's body after moving to it").into());
    }
    Ok(())
}

/// At the smallest window the bar folds its labels and Send stays whole.
pub(super) fn narrow() -> Result<()> {
    for (width, height) in [(theme::MIN_WIDTH, theme::MIN_HEIGHT), (px(1080.), px(760.))] {
        let mut fixture = Fixture::new("markdown-tour", 0., size(width, height), ThemeMode::Light)?;
        fixture.prompt("Summarize the notes.")?;
        fixture.wait("the turn to end", scenes::ended)?;
        send_inside(&mut fixture, "send", "composer-editor")?;
        press(&mut fixture, &["cmd-n"])?;
        send_inside(&mut fixture, "start-new-thread", "new-thread-editor")?;
    }
    log::info!("The bar keeps Send whole at narrow widths");
    Ok(())
}

fn send_inside(fixture: &mut Fixture, send: &str, card: &str) -> Result<()> {
    fixture.frame()?;
    let inside = fixture.window(|window, _| {
        let (Some(send), Some(card)) = (
            window.try_find(send.to_owned()),
            window.try_find(card.to_owned()),
        ) else {
            return false;
        };
        let (send, card) = (send.bounds(), card.bounds());
        send.size.width > px(20.)
            && send.origin.x >= card.origin.x
            && send.origin.x + send.size.width <= card.origin.x + card.size.width
    })?;
    if inside {
        Ok(())
    } else {
        Err(format!("{send} was clipped by its bar").into())
    }
}

fn trigger_focused(fixture: &mut Fixture, id: &str) -> Result<bool> {
    fixture.window(|window, _| {
        window
            .try_find(id.to_owned())
            .is_some_and(|node| node.focused() == Some(true))
    })
}
