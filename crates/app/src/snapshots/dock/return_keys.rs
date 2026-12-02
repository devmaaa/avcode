//! Drive the actual focused answer controls with keyboard input.

use avcode_events::PermissionId;
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::*;

use super::{press, waiting};
use crate::snapshots::{Fixture, Result};
use crate::thread::questions::DecisionId;

pub(super) fn check() -> Result<()> {
    for (control, shortcut) in [
        ("permission-allow", "cmd-1"),
        ("permission-always", "cmd-2"),
        ("permission-reject", "cmd-3"),
    ] {
        for activation in ["space", shortcut] {
            permission(control, activation)?;
        }
    }
    question("question-send", "space")?;
    question("question-send", "cmd-enter")?;
    question("question-decline", "space")
}

fn permission(control: &str, activation: &str) -> Result<()> {
    let mut fixture = Fixture::new(
        "permission",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    waiting(&mut fixture)?;
    let id = fixture
        .read(|view| match view.snapshot_deck_front().0? {
            crate::composer::deck::Card::Decision(DecisionId::Permission(id)) => Some(id),
            _ => None,
        })
        .ok_or("no front permission")?;
    focus(&mut fixture, control)?;
    return_keys(&mut fixture)?;
    assert_permission(&mut fixture, &id, control, "Return", false)?;
    press(&mut fixture, &[activation])?;
    assert_permission(&mut fixture, &id, control, activation, true)
}

fn assert_permission(
    fixture: &mut Fixture,
    id: &PermissionId,
    control: &str,
    key: &str,
    expected: bool,
) -> Result<()> {
    let sent = fixture.read(|view| view.snapshot_permission_sent(id));
    if sent == expected {
        Ok(())
    } else {
        Err(format!("{key} on focused {control}: sent={sent}, expected={expected}").into())
    }
}

fn question(control: &str, activation: &str) -> Result<()> {
    let mut fixture = Fixture::new(
        "question-options",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Dark,
    )?;
    fixture.prompt("Choose the settings for the replay project.")?;
    fixture.wait("the question", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_decision_count() > 0)
    })?;
    fixture.permission_ready()?;
    fixture.click("question-option-0-0")?;
    fixture.frame()?;
    focus(&mut fixture, control)?;
    return_keys(&mut fixture)?;
    if !fixture.read(|view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_decision_count() == 1)
    }) {
        return Err(format!("Return on focused {control} answered the question").into());
    }
    press(&mut fixture, &[activation])?;
    fixture.wait(&format!("{activation} answered {control}"), |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_decision_count() == 0)
    })
}

fn focus(fixture: &mut Fixture, control: &str) -> Result<()> {
    for _ in 0..60 {
        let focused = fixture.window(|window, cx| {
            if window
                .try_find(control.to_owned())
                .is_some_and(|node| node.focused() == Some(true) && node.disabled() != Some(true))
            {
                return true;
            }
            window.focus_next(cx);
            false
        })?;
        if focused {
            return Ok(());
        }
        fixture.frame()?;
    }
    Err(format!("could not focus the enabled {control}").into())
}

fn return_keys(fixture: &mut Fixture) -> Result<()> {
    fixture.window(|window, cx| {
        let keystroke = Keystroke::parse("enter")?;
        for sequence in [&[false][..], &[false, true, true], &[true], &[]] {
            for &is_held in sequence {
                window.dispatch_event(
                    KeyDownEvent {
                        keystroke: keystroke.clone(),
                        is_held,
                        prefer_character_input: false,
                    }
                    .to_platform_input(),
                    cx,
                );
            }
            window.dispatch_event(
                KeyUpEvent {
                    keystroke: keystroke.clone(),
                }
                .to_platform_input(),
                cx,
            );
        }
        Ok(())
    })?
}
