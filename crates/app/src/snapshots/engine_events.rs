//! Check command receipts and saved pages in the off-screen app.

use std::sync::Arc;

use avcode_engine::EngineConfig;
use avcode_events::{DriverSpec, StopReason};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size};

use super::{Fixture, Result};
use crate::new_thread::Edit;
use crate::thread::Item;

mod gate;
mod history;

pub(super) fn check() -> Result<()> {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        sending_and_switching(mode)?;
        stopped_opening(mode)?;
        stopped_turn(mode)?;
        rejected_draft(mode)?;
        disconnected(mode)?;
        history::paging(mode)?;
        history::resynchronize_waiting_decisions(mode)?;
        history::history_markers(mode)?;
        history::children(mode)?;
    }
    log::info!("engine event checks passed in light and dark");
    Ok(())
}

fn gated(gate: &gate::Gate, mode: ThemeMode) -> Result<Fixture> {
    Fixture::with_config(
        EngineConfig::default()
            .log_store(Arc::new(gate.clone()))
            .script_delay_factor(0.),
        size(px(960.), px(660.)),
        mode,
    )
}

fn sending_and_switching(mode: ThemeMode) -> Result<()> {
    const DRAFT: &str = "A draft saved once";
    let gate = gate::Gate::new(DRAFT, false);
    let mut fixture = gated(&gate, mode)?;
    let background = fixture.start("markdown-tour", None)?;
    let sender = fixture.start("markdown-tour", None)?;
    fixture.window(|window, cx| {
        window.input(DRAFT, cx);
        window.press("enter", cx);
        window.press("enter", cx);
    })?;
    fixture.frame()?;
    if !fixture.read(|view| {
        view.active_tab()
            .is_some_and(|tab| tab.sending() && tab.draft.as_ref() == DRAFT)
    }) {
        return Err("the draft disappeared before its receipt".into());
    }
    fixture.window(|window, cx| window.press("cmd-w", cx))?;
    fixture.open(&background)?;
    fixture.window(|window, cx| window.input("Leave this draft alone", cx))?;
    gate.release();
    fixture.wait("the closed thread’s prompt receipt", |view| {
        view.snapshot_thread_tab(&sender).is_some_and(|tab| {
            !tab.sending()
                && tab.draft.is_empty()
                && tab.copy.borrow().timeline.prompts().len() == 1
        })
    })?;
    if !fixture.read(|view| {
        view.active_tab().is_some_and(|tab| {
            tab.info.id == background && tab.draft.as_ref() == "Leave this draft alone"
        })
    }) {
        return Err("a receipt in a closed thread changed the current draft".into());
    }
    Ok(())
}

fn stopped_opening(mode: ThemeMode) -> Result<()> {
    const DRAFT: &str = "Keep this stopped opening";
    let gate = gate::Gate::new(DRAFT, false);
    let mut fixture = gated(&gate, mode)?;
    fixture.update(|view, window, cx| {
        view.open_new_thread(None, window, cx);
        view.change_draft(
            Edit::Driver(DriverSpec::Scripted {
                script: "markdown-tour".into(),
            }),
            cx,
        );
    })?;
    fixture.prompt(DRAFT)?;
    fixture.frame()?;
    fixture.click("start-new-thread")?;
    capture(&mut fixture, "stopping-opening", mode)?;
    gate.release();
    fixture.wait("the cancelled opening and its retained draft", |view| {
        view.active_tab().is_some_and(|tab| {
            let copy = tab.copy.borrow();
            !tab.stopping()
                && tab.draft.as_ref() == DRAFT
                && matches!(
                    copy.items().last(),
                    Some(Item::TurnEnd {
                        reason: StopReason::Cancelled,
                        ..
                    })
                )
                && !copy
                    .items()
                    .iter()
                    .any(|item| matches!(item, Item::Message { .. }))
        })
    })
}

fn stopped_turn(mode: ThemeMode) -> Result<()> {
    use crate::composer::submission::Stop;

    let gate = gate::Gate::turn_end();
    let mut fixture = gated(&gate, mode)?;
    fixture.start("permission", None)?;
    fixture.prompt("Wait for my permission")?;
    fixture.wait("a running turn to stop", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_count() == 1)
    })?;
    fixture.click("stop")?;
    fixture.wait("Stop receipt with the turn end still blocked", |view| {
        view.active_tab()
            .is_some_and(|tab| matches!(tab.stop, Stop::AwaitingEnd) && tab.stopping())
    })?;
    gate.release();
    fixture.wait("durable turn end to clear Stopping", |view| {
        view.active_tab()
            .is_some_and(|tab| !tab.stopping() && !tab.running())
    })
}

fn rejected_draft(mode: ThemeMode) -> Result<()> {
    const DRAFT: &str = "A rejected draft";
    let gate = gate::Gate::new(DRAFT, true);
    let mut fixture = gated(&gate, mode)?;
    fixture.start("markdown-tour", None)?;
    fixture.prompt(DRAFT)?;
    gate.release();
    fixture.wait("the draft and its rejection", |view| {
        view.active_tab().is_some_and(|tab| {
            !tab.sending()
                && tab.draft.as_ref() == DRAFT
                && tab
                    .notice
                    .as_ref()
                    .is_some_and(|notice| notice.contains("save"))
        })
    })
}

fn disconnected(mode: ThemeMode) -> Result<()> {
    let mut fixture = Fixture::new("markdown-tour", 0., size(px(960.), px(660.)), mode)?;
    fixture.window(|window, cx| window.input("Send after shutdown", cx))?;
    fixture.update(|view, window, cx| view.snapshot_submit_to_stopped_engine(window, cx))?;
    fixture.frame()?;
    if !fixture.window(|window, _| window.try_find("engine-stopped").is_some())?
        || !fixture.read(|view| {
            view.active_tab().is_some_and(|tab| {
                tab.draft.as_ref() == "Send after shutdown" && !tab.sending() && !tab.stopping()
            })
        })
    {
        return Err("a failed send did not settle immediately with the draft and a notice".into());
    }
    Ok(())
}

fn capture(fixture: &mut Fixture, scene: &str, mode: ThemeMode) -> Result<()> {
    let Some(target) = std::env::var_os("CARGO_TARGET_DIR") else {
        return Ok(());
    };
    let folder = std::path::Path::new(&target).join("avcode-snapshots");
    std::fs::create_dir_all(&folder)?;
    let mode = if mode == ThemeMode::Light {
        "light"
    } else {
        "dark"
    };
    fixture.save(&folder.join(format!("engine-events-{scene}-{mode}.png")))
}
