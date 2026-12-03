use std::time::Instant;

use gpui_kit::component::ThemeMode;
use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    ClipboardItem, InputEvent as _, KeyDownEvent, Keystroke, Modifiers, MouseButton, point, px,
    size,
};

use super::{Fixture, Result, scenes};
use crate::thread::Item;

pub(super) fn run() -> Result<()> {
    controls()?;
    selection()?;
    code_copy()
}

fn controls() -> Result<()> {
    let mut fixture = Fixture::new(
        "markdown-tour",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    let first = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("no initial thread")?;
    fixture.click("side-panel")?;
    fixture.frame()?;
    if !fixture.window(|window, _| {
        window
            .try_find("right-panel")
            .is_some_and(|item| item.visible())
    })? {
        return Err("the right-hand panel did not open".into());
    }
    fixture.click("side-panel")?;
    fixture.start("permission", None)?;
    fixture.window(|window, cx| {
        window.input("First line", cx);
        window.press("shift-enter", cx);
        window.input("Second line", cx);
        window.press("enter", cx);
    })?;
    fixture.wait("multiline prompt and pending permission", |view| {
        view.active_tab().is_some_and(|tab| {
            let copy = tab.copy.borrow();
            matches!(copy.items().first(), Some(Item::User { text }) if text == "First line\nSecond line")
                && matches!(copy.items().last(), Some(Item::Permission { outcome: None, .. }))
        })
    })?;
    fixture.click("stop")?;
    fixture.wait("Stop button to cancel", |view| {
        view.active_tab().is_some_and(|tab| {
            let copy = tab.copy.borrow();
            matches!(
                copy.items().last(),
                Some(Item::TurnEnd {
                    reason: avcode_events::StopReason::Cancelled,
                    ..
                })
            ) && copy.items().iter().any(|item| {
                matches!(
                    item,
                    Item::Permission {
                        outcome: Some(avcode_events::PermissionOutcome::Cancelled),
                        ..
                    }
                )
            })
        })
    })?;
    fixture.open(&first)?;
    log::info!("controls passed: sidebar return, panel, Enter, Shift+Enter and Stop");
    Ok(())
}

pub(super) fn selection() -> Result<()> {
    let mut fixture = Fixture::new(
        "long-thread",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    scenes::history(&mut fixture)?;
    let (item, user_key, answer_key) = scenes::scroll_history_to(&mut fixture, 11)?;
    message_and_thread_copy(&mut fixture, item)?;
    let started = Instant::now();
    let (within, cross) = fixture.window(|window, cx| {
        let user = window
            .within(("thread-row", user_key))
            .find("user-bubble")
            .bounds();
        let answer = window
            .within(("thread-row", answer_key))
            .find("answer-body")
            .bounds();
        let answer_start = point(answer.left() + px(3.), answer.top() + px(8.));
        let answer_end = point(answer.left() + px(245.), answer.top() + px(8.));
        window.drag(answer_start, answer_end, cx);
        window.press("cmd-c", cx);
        let within = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();

        let user_start = point(user.left() + px(14.), user.center().y);
        window.drag(user_start, answer_end, cx);
        window.press("cmd-c", cx);
        let cross = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        (within, cross)
    })?;
    if !within.contains("The entry is present")
        || !cross.contains("log entry")
        || !cross.contains("The entry is present")
    {
        return Err(format!(
            "selection did not copy both rows: within {within:?}, cross {cross:?}"
        )
        .into());
    }
    log::info!(
        "selection copied {} bytes inside one answer and {} bytes across two rows ({:.2} ms for both synthetic gestures)",
        within.len(),
        cross.len(),
        started.elapsed().as_secs_f64() * 1_000.
    );
    fixture.window(|window, cx| {
        window.dispatch_event(
            KeyDownEvent {
                keystroke: Keystroke {
                    modifiers: Modifiers::default(),
                    key: "z".into(),
                    key_char: Some("z".into()),
                },
                is_held: false,
                prefer_character_input: true,
            }
            .to_platform_input(),
            cx,
        );
        window.press("enter", cx);
    })?;
    fixture.wait(
        "typing from a selected answer to reach the composer",
        |view| {
            view.active_tab().is_some_and(|tab| {
                tab.copy.borrow().items().iter().any(|item| {
                    matches!(
                        item, Item::User { text } if text == "z"
                    )
                })
            })
        },
    )?;
    log::info!("typing from a selected answer focused the composer and sent the first character");
    let (_, user_key, _) = scenes::scroll_history_to(&mut fixture, 11)?;
    past_viewport(&mut fixture, user_key)
}

/// Copy thread, waiting for the Markdown its background task writes.
fn copy_thread(fixture: &mut Fixture) -> Result<String> {
    fixture.window(|window, cx| window.press("cmd-shift-c", cx))?;
    for _ in 0..400 {
        fixture.frame()?;
        let copied =
            fixture.window(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))?;
        if let Some(copied) = copied.filter(|copied| copied.starts_with("# ")) {
            return Ok(copied);
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    Err("Copy thread wrote no Markdown".into())
}

fn message_and_thread_copy(fixture: &mut Fixture, item: usize) -> Result<()> {
    fixture.click(("copy-message", item))?;
    let message = fixture.window(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))?;
    if message.as_deref() != Some("Check log entry **011**.") {
        return Err(
            format!("Copy message did not preserve the original Markdown: {message:?}").into(),
        );
    }
    let thread = copy_thread(fixture)?;
    if thread.matches("\n## You\n\n").count() != 500
        || thread.matches("\n## Harness\n\n").count() != 500
        || !thread.contains("**125**")
        || !thread.contains("**500**")
    {
        return Err("Copy thread missed Markdown in the virtual rows outside the viewport".into());
    }
    log::info!("message copy preserved its Markdown, and thread copy included 1,000 messages");
    Ok(())
}

fn past_viewport(fixture: &mut Fixture, user_key: usize) -> Result<()> {
    let marker = "selection probe";
    fixture.window(|window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(marker.into()));
        let user = window
            .within(("thread-row", user_key))
            .find("user-bubble")
            .bounds();
        let from = point(user.left() + px(14.), user.center().y);
        window.pointer_move(from, None, cx);
        window.pointer_down(from, MouseButton::Left, cx);
        window.pointer_move(point(from.x, from.y + px(20.)), Some(MouseButton::Left), cx);
    })?;
    let (_, _, answer_key) = scenes::scroll_history_to(fixture, 251)?;
    let selection = fixture.window(|window, cx| {
        let answer = window
            .within(("thread-row", answer_key))
            .find("answer-body")
            .bounds();
        let to = point(answer.left() + px(150.), answer.center().y);
        window.pointer_move(to, Some(MouseButton::Left), cx);
        window.pointer_up(to, MouseButton::Left, cx);
        window.press("cmd-c", cx);
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default()
    })?;
    if selection.contains("125") {
        return Err(
            "cross-viewport selection behaviour changed; update its visible scope label".into(),
        );
    }
    let full_thread = copy_thread(fixture)?;
    let earlier = full_thread.find("**011**");
    let middle = full_thread.find("**125**");
    let later = full_thread.find("**500**");
    if !matches!((earlier, middle, later), (Some(a), Some(b), Some(c)) if a < b && b < c) {
        return Err("Copy thread missed or reordered the virtual rows".into());
    }
    Ok(())
}

fn code_copy() -> Result<()> {
    let mut fixture = Fixture::new(
        "markdown-tour",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    fixture.prompt("Show the command and replay examples.")?;
    fixture.wait("markdown tour to finish", scenes::ended)?;
    fixture.frame()?;
    let copied = fixture
        .window(|window, cx| {
            let target = window
                .find_all("copy-code")
                .into_iter()
                .rfind(|item| item.visible())?;
            let at = target.bounds().center();
            window.pointer_move(at, None, cx);
            window.pointer_down(at, MouseButton::Left, cx);
            window.pointer_up(at, MouseButton::Left, cx);
            cx.read_from_clipboard().and_then(|item| item.text())
        })?
        .ok_or("Copy was not visible or wrote no clipboard text")?;
    if !copied.starts_with("import json") || copied.contains("```") {
        return Err(format!("Copy did not return the Python fence body: {copied:?}").into());
    }
    log::info!(
        "code Copy wrote {} bytes of Python without the fence",
        copied.len()
    );
    Ok(())
}
