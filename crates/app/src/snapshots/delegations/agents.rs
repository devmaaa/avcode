//! The Agents shelf over a parent with delegated threads: no trigger before
//! there are any; the parent first, then each delegated thread; a row opens
//! its thread and closes the shelf; a delegated thread lists its parent's
//! agents.

use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size};

use super::setup;
use crate::composer::dock::shelf::Shelf;
use crate::snapshots::{Fixture, Result};

fn visible(fixture: &mut Fixture, id: &str) -> Result<bool> {
    fixture.window(|window, _| {
        window
            .try_find(id.to_owned())
            .is_some_and(|node| node.visible())
    })
}

pub(super) fn check() -> Result<()> {
    let mut fixture = setup::fixture(
        "delegation-checks",
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    fixture.frame()?;
    if visible(&mut fixture, "thread-agents")? {
        return Err("the Agents trigger showed with no delegated thread".into());
    }
    setup::prompt(&mut fixture)?;
    setup::allow_all(&mut fixture)?;
    setup::waiting(&mut fixture, "storage")?;
    let (lookups, built) = fixture.read(|view| view.snapshot_agents_work());
    if lookups == 0 || built != 0 {
        return Err(format!("the closed Agents shelf built rows: {built}").into());
    }
    let parent = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("no parent thread")?;
    fixture.click("thread-agents")?;
    fixture.frame()?;
    if fixture.read(|view| view.snapshot_agents_work()).1 == 0 {
        return Err("the open Agents shelf did not build visible rows".into());
    }
    let rows = fixture.read(|view| view.snapshot_shelf_row_ids());
    if fixture.read(|view| view.snapshot_open_shelf()) != Some(Shelf::Agents)
        || rows.first().map(|row| row.to_string()) != Some(format!("agent-{}", parent.0))
        || rows.len() < 2
    {
        return Err(
            format!("the Agents shelf did not list the parent and its agents: {rows:?}").into(),
        );
    }
    let child = rows[1].to_string();
    fixture.click(child.clone())?;
    fixture.wait("the delegated thread to open", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.info.parent.as_ref() == Some(&parent))
    })?;
    if fixture.read(|view| view.snapshot_open_shelf()).is_some() {
        return Err("choosing a thread left the Agents shelf open".into());
    }
    fixture.frame()?;
    fixture.click("thread-agents")?;
    fixture.frame()?;
    let rows = fixture.read(|view| view.snapshot_shelf_row_ids());
    if rows.first().map(|row| row.to_string()) != Some(format!("agent-{}", parent.0))
        || !rows.iter().any(|row| row.as_ref() == child)
    {
        return Err(format!(
            "a delegated thread's shelf did not list its parent's agents: {rows:?}"
        )
        .into());
    }
    log::info!("The Agents shelf passed");
    Ok(())
}
