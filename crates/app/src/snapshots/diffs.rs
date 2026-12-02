//! Prepared tool calls for inspecting and timing diff cards.

use std::time::{Duration, Instant};

use avcode_engine::{EngineConfig, Script};
use avcode_events::{
    Diff, StopReason, ThreadEvent, ToolCall, ToolCallContent, ToolCallId, ToolKind, ToolStatus,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, px, size};

use super::{Fixture, Result, scenes};

pub(super) const SCENES: &[&str] = &["diff-endings", "diff-regions", "diff-empty", "diff-large"];

pub(super) fn config(name: &str) -> Option<EngineConfig> {
    let changes = match name {
        "diff-endings" => vec![change(
            "fixtures/日本 [replay]/endings.txt",
            Some("\told 界\r\n\r\nfirst\r\nlast\r\n".into()),
            "\tnew 🦀\r\n\r\nfirst\nlast".into(),
        )],
        "diff-regions" => vec![regions(90)],
        "diff-empty" => vec![
            change("new.txt", None, String::new()),
            change("cleared.txt", Some("previous\n".into()), String::new()),
            change("unchanged.txt", Some(String::new()), String::new()),
        ],
        _ => return None,
    };
    let script = Script::new()
        .emit(Duration::ZERO, tool(name, changes))
        .stream_message(Duration::ZERO, "The fixture is ready for review.", &[12]);
    Some(EngineConfig::default().script(name, script))
}

fn tool(name: &str, changes: Vec<Diff>) -> ThreadEvent {
    let mut call = ToolCall::new(
        ToolCallId::new(name),
        "Review fixture changes",
        ToolKind::Edit,
    );
    call.status = ToolStatus::Completed;
    call.content = changes.into_iter().map(ToolCallContent::Diff).collect();
    ThreadEvent::ToolCall(call)
}

fn change(path: &str, old_text: Option<String>, new_text: String) -> Diff {
    Diff {
        operation: None,
        unified_patch: None,
        path: path.into(),
        old_text,
        new_text,
    }
}

fn regions(rows: usize) -> Diff {
    let old = (1..=rows)
        .map(|line| {
            format!("record {line:05}    Replay keeps recorded messages in sequence order.\n")
        })
        .collect::<String>();
    let new = [5, rows / 2, rows - 5]
        .into_iter()
        .fold(old.clone(), |text, line| {
            text.replace(&format!("record {line:05}"), &format!("entry  {line:05}"))
        });
    change("fixtures/replay-log.txt", Some(old), new)
}

pub(super) fn wait_ready(fixture: &mut Fixture) -> Result<()> {
    let start = Instant::now();
    let mut slowest = Duration::ZERO;
    let mut frames = 0;
    let mut saw_preparing = visible(fixture, ("diff-preparing", 0usize))?;
    while !visible(fixture, ("diff-ready", 0usize))? {
        if start.elapsed() > Duration::from_secs(10) {
            return Err("timed out waiting for the diff card".into());
        }
        slowest = slowest.max(draw_frame(fixture)?);
        saw_preparing |= visible(fixture, ("diff-preparing", 0usize))?;
        fixture.cx.run_until_parked();
        frames += 1;
        std::thread::sleep(Duration::from_millis(1));
    }
    log::info!(
        "diff card ready in {:.2} ms after {frames} frames (slowest {:.2} ms, preparing visible: {saw_preparing})",
        start.elapsed().as_secs_f64() * 1000.,
        slowest.as_secs_f64() * 1000.,
    );
    Ok(())
}

fn draw_frame(fixture: &mut Fixture) -> Result<Duration> {
    let started = Instant::now();
    // The headless executor pumps foreground and background tasks together.
    // Measure the frame independently from that pump, as the desktop does.
    fixture.window(|window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
    })?;
    Ok(started.elapsed())
}

fn visible(fixture: &mut Fixture, id: impl Into<ElementId>) -> Result<bool> {
    fixture.window(|window, _| window.try_find(id).is_some_and(|element| element.visible()))
}

/// Exercise large rendering in isolation. The engine replaces oversized
/// inline tool payloads with a truncation marker before publishing the log.
pub(super) fn apply_large(fixture: &mut Fixture) -> Result<()> {
    super::thread_setup::timeline::apply(
        fixture,
        vec![
            ThreadEvent::UserMessage {
                text: "Review the generated replay log.".into(),
            },
            tool("diff-large", vec![regions(55_000)]),
            ThreadEvent::MessageChunk {
                text: "The fixture is ready for review.".into(),
            },
            ThreadEvent::TurnEnd {
                failure: None,
                reason: StopReason::Completed,
                detail: None,
                stop_origin: None,
            },
        ],
    )?;
    fixture.frame()?;
    Ok(())
}

pub(super) fn measure() -> Result<()> {
    let mut fixture = Fixture::new(
        "markdown-tour",
        1.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    let id = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("no thread for the large diff")?;
    apply_large(&mut fixture)?;
    let burst = fixture.start("burst", None)?;
    fixture.prompt("Show me how the replay checks work.")?;
    fixture.wait("other thread to begin streaming", |view| {
        scenes::answer_len(view) > 0 && !scenes::ended(view)
    })?;
    let before = fixture.read(scenes::answer_len);
    let start = Instant::now();
    fixture.update(|view, window, cx| {
        view.select_thread(&id, window, cx);
        view.reveal_conversation_item(&id, 1, true, cx);
    })?;
    log::info!("large diff first frame {:.2} ms (including reveal)", {
        draw_frame(&mut fixture)?;
        start.elapsed().as_secs_f64() * 1000.
    });
    wait_ready(&mut fixture)?;
    fixture.update(|view, window, cx| view.select_thread(&burst, window, cx))?;
    fixture.frame()?;
    log::info!(
        "stream in the other thread grew from {before} to {} bytes",
        fixture.read(scenes::answer_len)
    );
    fixture.wait("other thread to finish streaming", scenes::ended)
}

/// A large diff reaches its worker a bounded step a frame: drawing it never
/// copies the whole source in one frame on the window thread.
pub(super) fn check_handover() -> Result<()> {
    let mut fixture = Fixture::new(
        "markdown-tour",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    let id = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("no thread for the large diff")?;
    let (before, _) = crate::diff::snapshot_steps();
    apply_large(&mut fixture)?;
    fixture.update(|view, _, cx| view.reveal_conversation_item(&id, 1, true, cx))?;
    wait_ready(&mut fixture)?;
    let (after, largest) = crate::diff::snapshot_steps();
    let source = regions(55_000);
    let bytes = source.new_text.len() + source.old_text.as_ref().map_or(0, String::len);
    let least = bytes / crate::diff::STEP_BYTES;
    if after - before < least || largest > crate::diff::STEP_BYTES {
        return Err(format!(
            "a {bytes}-byte diff reached its worker in {} steps of at most {largest} bytes",
            after - before
        )
        .into());
    }
    Ok(())
}
