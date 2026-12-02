//! The directory navigator's list scrolls inside its box: with more folders
//! than fit, the last one starts below the fold, and moving the highlight to
//! it with the keyboard brings it wholly into view.

use std::path::PathBuf;

use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size};

use super::press;
use crate::snapshots::{Fixture, Result, scenes};

const FOLDERS: usize = 16;

pub(super) fn check() -> Result<()> {
    let mut fixture = Fixture::new(
        "markdown-tour",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    fixture.prompt("Summarize the notes.")?;
    fixture.wait("the turn to end", scenes::ended)?;
    fixture.click("add-working-folder")?;
    let names: Vec<String> = (0..FOLDERS)
        .map(|index| format!("folder-{index:02}"))
        .collect();
    let entries: Vec<(&str, bool)> = names.iter().map(|name| (name.as_str(), false)).collect();
    fixture.update(|view, _, cx| {
        view.snapshot_directories(PathBuf::from("/Projects/home"), &entries, cx);
    })?;
    fixture.frame()?;
    let last = ("dir-entry", FOLDERS - 1);
    let inside = |fixture: &mut Fixture| {
        fixture.window(|window, _| {
            let (Some(row), Some(list)) =
                (window.try_find(last), window.try_find("dir-picker-list"))
            else {
                return None;
            };
            let (row, list) = (row.bounds(), list.bounds());
            Some(
                row.origin.y >= list.origin.y
                    && row.origin.y + row.size.height <= list.origin.y + list.size.height,
            )
        })
    };
    if inside(&mut fixture)? != Some(false) {
        return Err("the navigator's last folder was not below the fold".into());
    }
    for _ in 1..FOLDERS {
        press(&mut fixture, &["down"])?;
    }
    if inside(&mut fixture)? != Some(true) {
        return Err("the navigator's last folder stayed cut after moving to it".into());
    }
    log::info!("The navigator keeps the highlighted folder in view");
    Ok(())
}
