//! Off-screen cases for what the composer says while a turn is running.

use std::time::Duration;

use avcode_engine::{EngineConfig, Script};
use avcode_events::ThreadEvent;
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size};

use crate::snapshots::{Fixture, Result, scenes};

const FOLLOW_UP: &str = "Also update the README.";

/// Return while the harness works keeps the draft, sends nothing and says
/// why; the line goes away with the turn.
pub(super) fn return_while_running() -> Result<()> {
    let script = Script::new()
        .emit(
            Duration::ZERO,
            ThreadEvent::MessageChunk {
                text: "Working through the notes.".into(),
            },
        )
        .emit(
            Duration::from_secs(30),
            ThreadEvent::MessageChunk {
                text: "Done.".into(),
            },
        );
    let mut fixture = Fixture::with_config(
        EngineConfig::default().script("busy-demo", script),
        size(px(670.), px(440.)),
        ThemeMode::Light,
    )?;
    fixture.start("busy-demo", None)?;
    fixture.prompt("Check the notes.")?;
    fixture.wait("the scripted turn to be running", |view| {
        view.active_tab().is_some_and(|tab| tab.running())
    })?;
    fixture.prompt(FOLLOW_UP)?;
    fixture.frame()?;
    let (draft, prompts) = fixture.read(|view| {
        view.active_tab().map_or((String::new(), 0), |tab| {
            (
                tab.draft.to_string(),
                tab.copy.borrow().timeline.prompts().len(),
            )
        })
    });
    if draft != FOLLOW_UP || prompts != 1 {
        return Err(format!("Return while running changed the draft or sent it: {draft:?}").into());
    }
    let notice = fixture.read(|view| view.snapshot_composer_notice());
    if notice.as_deref() != Some(crate::composer::return_key::TURN_RUNNING) {
        return Err(format!("Return while running said nothing: {notice:?}").into());
    }
    fixture.click("stop")?;
    fixture.wait("the stopped turn to end", scenes::ended)?;
    if let Some(notice) = fixture.read(|view| view.snapshot_composer_notice()) {
        return Err(format!("the running notice outlived the turn: {notice}").into());
    }
    if fixture.read(|view| view.active_tab().map(|tab| tab.draft.to_string()))
        != Some(FOLLOW_UP.into())
    {
        return Err("the follow-up draft did not survive the stopped turn".into());
    }
    Ok(())
}

/// A turn the harness has gone quiet in says so on its state line, with
/// Stop still there, and goes back to working when word comes.
pub(super) fn stalled() -> Result<()> {
    let script = Script::new()
        .emit(
            Duration::ZERO,
            ThreadEvent::MessageChunk {
                text: "Waiting on the build.".into(),
            },
        )
        .emit(Duration::ZERO, ThreadEvent::TurnProgress { stalled: true })
        .emit(
            Duration::from_secs(30),
            ThreadEvent::TurnProgress { stalled: false },
        );
    let mut fixture = Fixture::with_config(
        EngineConfig::default().script("stalled-demo", script),
        size(px(670.), px(440.)),
        ThemeMode::Light,
    )?;
    fixture.start("stalled-demo", None)?;
    fixture.prompt("Build the project.")?;
    fixture.wait("the turn to stall", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.running() && tab.copy.borrow().stalled())
    })?;
    fixture.frame()?;
    let (line, stop) = fixture.window(|window, _| {
        (
            window.find("turn-state").label().map(str::to_owned),
            window.find("stop").visible(),
        )
    })?;
    if !line.as_deref().is_some_and(|line| {
        line.starts_with("Stalled") && line.contains(crate::conversation::turn::STALLED)
    }) || !stop
    {
        return Err(
            format!("a stalled turn was not shown with Stop: {line:?}, Stop {stop}").into(),
        );
    }
    let summary = fixture.read(|view| {
        view.active_tab()
            .and_then(|tab| view.delegation_summary(&tab.info.id))
            .map(crate::sidebar_status::Status::of)
    });
    if summary != Some(crate::sidebar_status::Status::Stalled) {
        return Err(format!("the thread list did not show the stall: {summary:?}").into());
    }
    fixture.click("stop")?;
    fixture.wait("the stalled turn to end", scenes::ended)
}

/// An idle thread whose usage window resets is drawn again when the reset
/// passes, so its notice goes away with nothing else moving; the clock
/// sleeps until then.
pub(super) fn usage_reset_redraws() -> Result<()> {
    use avcode_events::{UsageLimits, UsageWindow};
    let script = Script::new().emit(
        Duration::ZERO,
        ThreadEvent::MessageChunk {
            text: "Done for now.".into(),
        },
    );
    let mut fixture = Fixture::with_config(
        EngineConfig::default().script("usage-reset", script),
        size(px(670.), px(440.)),
        ThemeMode::Light,
    )?;
    let id = fixture.start("usage-reset", None)?;
    fixture.prompt("Check the limits.")?;
    fixture.wait("the turn to end", scenes::ended)?;
    let reset = 1_796_040_000_000;
    fixture.update(|view, _, cx| view.set_snapshot_clock(move || reset - 60_000, cx))?;
    // The person looks at the window: a focused window waits for the reset.
    fixture.focus_window()?;
    let limits = UsageLimits {
        primary: Some(UsageWindow {
            used_percent: Some(100.),
            window_minutes: Some(300),
            reset_at_ms: Some(reset),
        }),
        secondary: None,
    };
    fixture.update(|view, window, cx| {
        let seq = view
            .active_tab()
            .and_then(|tab| tab.copy.borrow().last_seq())
            .map(avcode_events::Seq::next)
            .unwrap_or(avcode_events::Seq::FIRST);
        view.apply_batch(
            vec![avcode_events::EngineEvent::Thread {
                thread: id.clone(),
                entry: avcode_events::ThreadLogEntry {
                    seq,
                    time_ms: 0,
                    event: ThreadEvent::UsageLimits(limits),
                },
            }],
            window,
            cx,
        );
    })?;
    fixture.frame()?;
    // The window wakes when the reset takes the notice away, not before.
    let (_, next) = fixture.read(|view| view.snapshot_clock());
    if next != Some(reset) {
        return Err(format!("the idle clock waits for {next:?}, not the reset {reset}").into());
    }
    Ok(())
}
