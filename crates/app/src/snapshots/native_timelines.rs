//! Native timelines and retained drafts in a window with a scripted engine.

use std::path::Path;

use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ListOffset, Pixels, Size, px, size};

use super::{Fixture, Result, scenes};

mod drafts;
mod events;

pub(super) const GALLERY: &str = "native-timelines";

const SCENES: &[&str] = &[
    "native-parallel",
    "native-waiting",
    "native-failed",
    "native-nested",
    "native-open-working",
    "native-open-waiting",
    "native-open-settled",
    "native-open-interrupted",
    "native-partial",
];

pub(super) fn captures(
    requested: &str,
    modes: &[(&str, ThemeMode)],
    dimensions: Size<Pixels>,
    output: &Path,
    dimensions_label: &str,
) -> Result<bool> {
    if requested != GALLERY && !SCENES.contains(&requested) {
        return Ok(false);
    }
    for &scene in SCENES
        .iter()
        .filter(|&&scene| requested == GALLERY || requested == scene)
    {
        for &(label, mode) in modes {
            let mut fixture = Fixture::new("native-subagents", 0., dimensions, mode)?;
            events::show(scene, &mut fixture)?;
            let file = output.join(format!("{scene}-{label}-{dimensions_label}.png"));
            fixture.save(&file)?;
            log::info!("saved {}", file.display());
        }
    }
    Ok(true)
}

pub(super) fn check() -> Result<()> {
    navigation()?;
    permission()?;
    drafts::undo()?;
    drafts::viewport()?;
    log::info!("Native timeline and composer checks passed (4 cases).");
    Ok(())
}

fn navigation() -> Result<()> {
    let mut fixture = Fixture::new(
        "native-subagents",
        0.,
        size(px(670.), px(440.)),
        ThemeMode::Dark,
    )?;
    events::history(&mut fixture)?;
    fixture.update(|view, _, cx| {
        let Some(tab) = view.active_tab() else { return };
        let copy = tab.copy.borrow();
        let Some(row) = copy
            .native
            .slot("tests")
            .and_then(|item| copy.timeline.row(item))
        else {
            return;
        };
        let item = copy.timeline.rows()[row];
        let thread = tab.info.id.clone();
        drop(copy);
        view.toggle_activity(&thread, item, cx);
        let Some(tab) = view.active_tab() else { return };
        tab.list.scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: px(11.),
        });
    })?;
    fixture.frame()?;
    let position = scroll(&mut fixture)?;
    focus_card(&mut fixture)?;
    fixture.window(|window, cx| window.press("enter", cx))?;
    fixture.frame()?;
    assert_native(&mut fixture, "tests")?;
    fixture.window(|window, cx| window.press("alt-right", cx))?;
    fixture.frame()?;
    assert_native(&mut fixture, "build")?;
    let following = fixture.read(|view| {
        view.active_tab()
            .and_then(|tab| tab.native.as_ref())
            .is_some_and(|open| open.list.is_following_tail())
    });
    if following {
        return Err(
            "A stopped subagent opened as though it were still following new activity".into(),
        );
    }
    fixture.window(|window, cx| window.press("escape", cx))?;
    fixture.frame()?;
    if scroll(&mut fixture)? != position {
        return Err("Back to the owning thread changed its scroll position".into());
    }
    Ok(())
}

fn focus_card(fixture: &mut Fixture) -> Result<()> {
    for _ in 0..40 {
        let focused = fixture.window(|window, _| {
            window.try_find("native-card-tests").is_some_and(|card| {
                card.label()
                    .is_some_and(|label| label.starts_with("Open Review replay tests"))
                    && card.focused() == Some(true)
            })
        })?;
        if focused {
            return Ok(());
        }
        fixture.window(|window, cx| window.press("tab", cx))?;
        fixture.frame()?;
    }
    Err("Tab could not reach the native subagent card".into())
}

fn scroll(fixture: &mut Fixture) -> Result<ListOffset> {
    fixture
        .read(|view| view.active_tab().map(|tab| tab.list.logical_scroll_top()))
        .ok_or_else(|| "missing owning thread".into())
}

fn assert_native(fixture: &mut Fixture, id: &str) -> Result<()> {
    let open = fixture.read(|view| {
        view.active_tab()
            .and_then(|tab| tab.native.as_ref())
            .is_some_and(|open| open.id == id)
    });
    let read_only = fixture.window(|window, _| {
        window.try_find("native-timeline").is_some() && window.try_find("composer-editor").is_none()
    })?;
    if !open || !read_only {
        return Err(format!("The read-only timeline for {id} did not open").into());
    }
    Ok(())
}

fn permission() -> Result<()> {
    let mut fixture = Fixture::new(
        "native-subagents",
        0.,
        size(px(670.), px(440.)),
        ThemeMode::Light,
    )?;
    fixture.prompt("Review the tests and build settings.")?;
    fixture.wait("native permission request", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_count() == 1)
    })?;
    fixture.click("permission-show-native")?;
    fixture.frame()?;
    assert_native(&mut fixture, "review-build")?;
    // The main thread's tucked preference is irrelevant to this surface.
    fixture.update(|view, window, cx| view.tuck_deck(window, cx))?;
    fixture.frame()?;
    let link = fixture.window(|window, _| window.find_all("permission-decision").len())?;
    if link != 1 {
        return Err("Expected one set of permission choices".into());
    }
    let answer_link = fixture
        .read(|view| {
            let tab = view.active_tab()?;
            let copy = tab.copy.borrow();
            let index = copy.pending().next()?;
            let crate::thread::Item::Permission { id, .. } = &copy.items()[index] else {
                return None;
            };
            Some(format!("native-answer-{}", id.0))
        })
        .ok_or("No native permission link")?;
    fixture.click(gpui_kit::SharedString::from(answer_link))?;
    fixture.permission_ready()?;
    fixture.window(|window, cx| window.press("cmd-1", cx))?;
    fixture.wait("owning thread to finish after Allow once", scenes::ended)?;
    let answered = fixture.read(|view| {
        view.active_tab().is_some_and(|tab| {
            let copy = tab.copy.borrow();
            copy.native.get("review-build").is_some_and(|agent| {
                agent.timeline.items().iter().any(|item| {
                    matches!(
                        item,
                        crate::thread::Item::Permission {
                            outcome: Some(avcode_events::PermissionOutcome::Selected { .. }),
                            ..
                        }
                    )
                })
            })
        })
    });
    if !answered {
        return Err("Allow once was not recorded in the native timeline".into());
    }
    Ok(())
}
