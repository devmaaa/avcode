//! Prepared tool calls for inspecting and timing diff cards.

use std::time::{Duration, Instant};

use avcode_engine::{EngineConfig, Script};
use avcode_events::{
    Diff, ThreadEvent, ThreadId, ToolCall, ToolCallContent, ToolCallId, ToolKind, ToolStatus,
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
        "diff-large" => vec![regions(LARGE_ROWS)],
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

const LARGE_ROWS: usize = 55_000;

fn save_large(fixture: &mut Fixture) -> Result<()> {
    fixture.prompt("Review the generated replay log.")?;
    fixture.wait("the turn with the large diff to finish", scenes::ended)
}

// Open the saved original through the normal review path. The thread log
// retains only its bounded preview in the history window.
fn open_large(fixture: &mut Fixture, thread: &ThreadId) -> Result<()> {
    fixture.update(|view, _, cx| view.reveal_conversation_item(thread, 1, true, cx))?;
    fixture.frame()?;
    fixture.click(("load-tool-content", 1usize))
}

pub(super) fn play_large(fixture: &mut Fixture) -> Result<()> {
    let thread = active_thread(fixture)?;
    save_large(fixture)?;
    open_large(fixture, &thread)?;
    wait_ready(fixture)
}

fn active_thread(fixture: &mut Fixture) -> Result<ThreadId> {
    fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or_else(|| "no thread for the large diff".into())
}

fn large_fixture() -> Result<Fixture> {
    let config = config("diff-large").ok_or("missing large diff script")?;
    Fixture::with_config(config, size(px(1080.), px(760.)), ThemeMode::Light)
}

pub(super) fn measure() -> Result<()> {
    let mut fixture = large_fixture()?;
    let id = fixture.start("diff-large", None)?;
    save_large(&mut fixture)?;
    let burst = fixture.start("burst", None)?;
    fixture.prompt("Show me how the replay checks work.")?;
    fixture.wait("other thread to begin streaming", |view| {
        scenes::answer_len(view) > 0 && !scenes::ended(view)
    })?;
    let before = fixture.read(scenes::answer_len);
    let start = Instant::now();
    fixture.update(|view, window, cx| view.select_thread(&id, window, cx))?;
    open_large(&mut fixture, &id)?;
    log::info!(
        "opened the large diff review in {:.2} ms",
        start.elapsed().as_secs_f64() * 1000.
    );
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
    let mut fixture = large_fixture()?;
    let id = fixture.start("diff-large", None)?;
    save_large(&mut fixture)?;
    let (before, _) = crate::diff::snapshot_steps();
    open_large(&mut fixture, &id)?;
    wait_ready(&mut fixture)?;
    let (after, largest) = crate::diff::snapshot_steps();
    let source = regions(LARGE_ROWS);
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
