//! Off-screen delegation scenes against the scripted engine and prepared logs.

use std::path::Path;

use gpui_kit::component::ThemeMode;
use gpui_kit::{Pixels, Size};

use super::{Fixture, Result};

mod agents;
mod checks;
mod mixed;
mod restart;
mod setup;
mod unavailable;

const GALLERY: &str = "delegations";
const SCENES: &[&str] = &[
    "delegation-ask-short",
    "delegation-ask-long",
    "delegation-ask-narrowed",
    "delegation-cohort",
    "delegation-parent-waiting",
    "delegation-deliver",
    "delegation-recovered-results",
    "delegation-results",
    "delegation-read-only",
    "delegation-limit-depth",
    "delegation-limit-children",
    "delegation-limit-app",
    "delegation-limit-harness",
    "delegation-limit-turn",
    "delegation-child-failed",
    "delegation-child-cancelled",
    "delegation-confirm-cancel",
    "delegation-confirm-stop",
    "delegation-child-attention",
    "delegation-child-permission",
    "delegation-child-header",
    "delegation-agents-shelf",
    "delegation-thread-tree",
    "mixed-turn",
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
            let mut fixture = prepare(scene, dimensions, mode)?;
            let file = output.join(format!("{scene}-{label}-{dimensions_label}.png"));
            fixture.save(&file)?;
            log::info!("saved {}", file.display());
        }
    }
    Ok(true)
}

pub(super) fn prepare(scene: &str, dimensions: Size<Pixels>, mode: ThemeMode) -> Result<Fixture> {
    if scene == "delegation-recovered-results" {
        return restart::fixture(dimensions, mode);
    }
    let mut fixture = setup::fixture(scene, dimensions, mode)?;
    match scene {
        "delegation-ask-narrowed" => unavailable::narrowed(&mut fixture)?,
        name if name.starts_with("delegation-limit-") => unavailable::limit(&mut fixture, name)?,
        "delegation-read-only" => {
            setup::set_mode(&mut fixture, avcode_events::PermissionMode::ReadOnly)?;
            setup::prompt(&mut fixture)?;
            setup::wait_for_state(
                &mut fixture,
                "storage",
                crate::thread::delegation::CardState::Refused,
            )?;
        }
        "delegation-ask-short" | "delegation-ask-long" => {
            setup::prompt(&mut fixture)?;
            setup::wait_for_permission(&mut fixture)?;
        }
        "mixed-turn" => {
            setup::prompt(&mut fixture)?;
            setup::wait_for_permission(&mut fixture)?;
            mixed::show(&mut fixture)?;
        }
        scene => after_permission(&mut fixture, scene)?,
    }
    // Pictures show a request after its settling time.
    fixture.permission_ready()?;
    Ok(fixture)
}

fn after_permission(fixture: &mut Fixture, scene: &str) -> Result<()> {
    setup::prompt(fixture)?;
    setup::allow_all(fixture)?;
    if scene == "delegation-child-failed" {
        return setup::wait_for_state(
            fixture,
            "tests",
            crate::thread::delegation::CardState::Failed,
        );
    }
    setup::waiting(fixture, "storage")?;
    match scene {
        "delegation-results" => {
            setup::open_child(fixture, "storage")?;
            fixture.permission_ready()?;
            fixture.click("permission-allow")?;
            fixture.click("title-parent")?;
            setup::wait_for_wake(fixture)?;
            fixture.wait("the results turn to finish", |view| {
                view.active_tab().is_some_and(|tab| !tab.running())
            })?;
            fixture.update(|view, _, cx| view.latest_reply(cx))?;
        }
        "delegation-deliver" => {
            fixture.click("stop-delegation-subtree")?;
            fixture.frame()?;
            fixture.click("confirm-subtree-stop")?;
            setup::wait_for_delivery(fixture)?;
        }
        "delegation-child-permission" | "delegation-child-header" => {
            setup::open_child(fixture, "storage")?;
            if scene == "delegation-child-header" {
                fixture.permission_ready()?;
                fixture.click("permission-allow")?;
                fixture.wait("the child turn to settle", |view| {
                    view.active_tab().is_some_and(|tab| !tab.running())
                })?;
                fixture.update(|view, _, _| {
                    if let Some(tab) = view.active_tab() {
                        tab.list.scroll_to(gpui_kit::ListOffset {
                            item_ix: 0,
                            offset_in_item: gpui_kit::px(0.),
                        });
                    }
                })?;
            }
        }
        "delegation-confirm-stop" => {
            fixture.permission_ready()?;
            fixture.click("stop-delegation-subtree")?;
        }
        "delegation-confirm-cancel" => {
            fixture.permission_ready()?;
            let item = setup::item(fixture, "storage")?;
            fixture.click(("cancel-delegation", item))?;
        }
        "delegation-child-cancelled" => {
            let item = setup::item(fixture, "storage")?;
            fixture.click(("cancel-delegation", item))?;
            fixture.frame()?;
            fixture.click("confirm-cancel-delegation")?;
            setup::wait_for_state(
                fixture,
                "storage",
                crate::thread::delegation::CardState::Cancelled,
            )?;
            setup::open_activity(fixture, item)?;
        }
        "delegation-cohort" => {
            setup::wait_for_state(
                fixture,
                "tests",
                crate::thread::delegation::CardState::Failed,
            )?;
            let item = setup::item(fixture, "tests")?;
            setup::open_activity(fixture, item)?;
        }
        "delegation-parent-waiting" => fixture.wait("two unfinished assignments", |view| {
            view.active_tab()
                .and_then(|tab| view.delegation_summary(&tab.info.id))
                .and_then(|summary| summary.delegations)
                .is_some_and(|overview| overview.unfinished == 2)
        })?,
        "delegation-thread-tree" => setup::verify_tree(fixture)?,
        "delegation-agents-shelf" => fixture.click("thread-agents")?,
        _ => {}
    }
    Ok(())
}

pub(super) use checks::run as check;
