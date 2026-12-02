//! Paint the same conversation with oversized fences and individual tokens.

use std::time::Duration;

use avcode_events::{StopReason, ThreadEvent};
use gpui_kit::component::ThemeMode;
use gpui_kit::{px, size};

use super::{Fixture, Result, thread_setup::timeline};

pub(super) fn scene(fixture: &mut Fixture) -> Result<()> {
    let chunks = fence();
    append(fixture, &chunks, "Show the full command output.")?;
    Ok(())
}

pub(super) fn measure() -> Result<()> {
    let mut fixture = Fixture::new(
        "markdown-tour",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    let fence = fence();
    let token = ["界".repeat(100_000)];
    for (label, prompt, source) in [
        (
            "oversized fence CPU frame",
            "Show the full command output.",
            fence.as_slice(),
        ),
        (
            "oversized token CPU frame",
            "Show the full identifier.",
            token.as_slice(),
        ),
    ] {
        let mut frames = append(&mut fixture, source, prompt)?;
        super::measure::summary(label, &mut frames);
        check_copy(&mut fixture, &source.concat())?;
    }
    Ok(())
}

fn fence() -> Vec<String> {
    let mut fence = vec!["```text\n".into()];
    fence.extend(std::iter::repeat_n(
        "check passed after rebuilding\n".repeat(8_000),
        5,
    ));
    fence.push("```\n".into());
    fence
}

fn append(fixture: &mut Fixture, chunks: &[String], prompt: &str) -> Result<Vec<Duration>> {
    timeline::apply(
        fixture,
        vec![ThreadEvent::UserMessage {
            text: prompt.into(),
        }],
    )?;
    let mut frames = Vec::new();
    for text in chunks {
        timeline::apply(
            fixture,
            vec![ThreadEvent::MessageChunk { text: text.clone() }],
        )?;
        frames.push(fixture.frame()?);
    }
    timeline::apply(
        fixture,
        vec![ThreadEvent::TurnEnd {
            failure: None,
            stop_origin: None,
            reason: StopReason::Completed,
            detail: None,
        }],
    )?;
    frames.push(fixture.frame()?);
    Ok(frames)
}

fn check_copy(fixture: &mut Fixture, original: &str) -> Result<()> {
    let (id, index) = fixture
        .read(|view| {
            let tab = view.active_tab()?;
            Some((
                tab.info.id.clone(),
                tab.copy.borrow().items().len().checked_sub(1)?,
            ))
        })
        .ok_or("no oversized answer to copy")?;
    fixture.update(|view, _, cx| view.copy_answer(&id, index, cx))?;
    let copied = fixture.window(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))?;
    if copied.as_deref() != Some(original) {
        return Err("Copy message dropped text from an oversized answer".into());
    }
    Ok(())
}
