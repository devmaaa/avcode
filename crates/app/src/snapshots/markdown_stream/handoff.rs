use std::time::{Duration, Instant};

use super::{Result, Window2, probe, snapshot_stream};
use gpui_kit::{
    Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, PlatformInput, point, px,
};

pub(super) fn check(window: &mut Window2) -> Result<()> {
    let cold = no_blank_frame(window, false);
    let replaced = no_blank_frame(window, true);
    let selection = selection_survives(window, "A **selected** reply.", "A selected reply.");
    let held = selection_survives(window, "A **selected", "A selected");
    let word = word_survives(window);
    let failures: Vec<_> = [cold, replaced, selection, held, word]
        .into_iter()
        .filter_map(Result::err)
        .collect();
    if !failures.is_empty() {
        return Err(failures
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            .into());
    }
    Ok(())
}

fn no_blank_frame(window: &mut Window2, correction: bool) -> Result<()> {
    window.host(|host, cx| host.probe = probe(cx))?;
    let old = if correction {
        window.feed("Original **reply**", false)?;
        Some(window.height("streamed")?)
    } else {
        None
    };
    let text = "# Heading with **emphasis**, &amp;, and text for the deferred view\n\n".repeat(70);
    window.host(|host, cx| {
        if correction {
            host.probe.revise(1, cx);
        }
        host.probe.update(&text, false, cx);
    })?;
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        window.frame()?;
        let height = window.height("streamed")?;
        if height <= Pixels::ZERO {
            return Err(
                format!("a large finished part drew blank (correction={correction})").into(),
            );
        }
        if window.host(|host, cx| host.probe.final_is_visible(cx))? {
            return Ok(());
        }
        if old.is_some_and(|old| height != old) {
            return Err(
                "the correction discarded the previous view before parsing finished".into(),
            );
        }
        if Instant::now() >= deadline {
            return Err("the ready final did not replace its temporary view".into());
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn word_survives(window: &mut Window2) -> Result<()> {
    window.host(|host, cx| host.probe = probe(cx))?;
    let text = "A **selected** reply.";
    window.feed(text, true)?;
    window
        .cx
        .update_window(window.window.into(), |_, window, cx| {
            let position = point(px(44.), px(24.));
            let button = MouseButton::Left;
            let modifiers = Modifiers::default();
            let click_count = 2;
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    position,
                    button,
                    modifiers,
                    click_count,
                    first_mouse: false,
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    position,
                    button,
                    modifiers,
                    click_count,
                }),
                cx,
            );
        })?;
    window.frame()?;
    let before = window.host(|host, cx| host.probe.selected(cx))?;
    window.feed(text, false)?;
    let after = window.host(|host, cx| host.probe.selected(cx))?;
    if before != "selected" || after != before {
        return Err(format!(
            "double-click selected {before:?} before and {after:?} after the swap"
        )
        .into());
    }
    if !window.host(|host, cx| host.probe.final_is_visible(cx))? {
        return Err("the mapped word selection kept the preview on screen".into());
    }
    Ok(())
}

fn selection_survives(window: &mut Window2, text: &str, expected: &str) -> Result<()> {
    window.host(|host, cx| host.probe = probe(cx))?;
    window.feed(text, true)?;
    window.host(|host, cx| {
        snapshot_stream::start(cx);
        host.probe.select_preview(cx);
    })?;
    window.frame()?;
    let before = window.host(|host, cx| host.probe.selected(cx))?;
    if before.trim() != expected {
        return Err(format!("the preview could not select the prepared text: {before:?}").into());
    }
    window.feed(text, false)?;
    let after = window.host(|host, cx| host.probe.selected(cx))?;
    if after != before {
        return Err(format!("the final swap dropped {before:?}; selection now {after:?}").into());
    }
    if text == "A **selected" {
        if window.host(|host, cx| host.probe.final_is_visible(cx))? {
            return Err("the unmappable selection did not keep the preview on screen".into());
        }
        window.host(|host, cx| host.probe.clear_preview_selection(cx))?;
        window.frames()?;
        if !window.host(|host, cx| host.probe.final_is_visible(cx))? {
            return Err("clearing the selection did not release the preview".into());
        }
        let drawn = window.host(|host, cx| host.probe.rendered(cx))?;
        if drawn.trim() != text {
            return Err(format!("clearing the selection left {drawn:?} in the final view").into());
        }
    }
    Ok(())
}
