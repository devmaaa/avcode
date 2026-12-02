//! Drive the app's regular off-screen controls against the converted database.

use std::time::{Duration, Instant};

use avcode_engine::EngineConfig;
use avcode_engine::session_measure::{Data, Page, Session, replay_turns};
use avcode_events::ThreadId;
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    ClipboardEntry, KeyDownEvent, KeyUpEvent, Keystroke, ListState, PlatformInput, ScrollDelta,
    ScrollEvent, point, px, size,
};
use serde_json::json;

use super::samples::{Samples, ms, sleep_until};
use super::{Result, StageError, history, stream};
use crate::snapshots::Fixture;
use crate::view::WorkspaceView;

pub(super) fn run(case: &str, data: &Data) -> Result<()> {
    let counts = data.counts()?;
    let session = counts
        .sessions
        .first()
        .ok_or(StageError("no converted threads"))?;
    gpui_kit::profiler::set_trace_enabled(true);
    if case == "switch" {
        return switch(data, &counts.sessions);
    }
    let replay = matches!(case, "stream-tail" | "stream-reading")
        .then(|| replay_turns(&data.database(), &session.id()))
        .transpose()?;
    let mut fixture = workspace(data)?;
    wait_sidebar(&mut fixture, counts.sessions.len())?;
    open(&mut fixture, session, (case == "cold").then_some("cold"))?;
    match case {
        "cold" => Ok(()),
        "history" => history::play(&mut fixture, session),
        "find" => find(&mut fixture, session),
        "copy" => copy(&mut fixture, session),
        "stream-tail" | "stream-reading" => stream::play(
            &mut fixture,
            case,
            replay.ok_or(StageError("stream is missing"))?,
        ),
        "idle" => idle(&mut fixture),
        _ => Err(StageError("unknown measurement case").into()),
    }
}

fn workspace(data: &Data) -> Result<Fixture> {
    let mut fixture = Fixture::with_config(
        EngineConfig::default().database_path(data.database()),
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    fixture.update(|view, _, cx| view.use_disk_for_snapshot_folders(cx))?;
    Ok(fixture)
}

fn wait_sidebar(fixture: &mut Fixture, expected: usize) -> Result<()> {
    Samples::new()?.wait(fixture, "sidebar did not load all threads", |fixture| {
        Ok(fixture.read(|view| {
            view.sidebar_idle()
                && view
                    .thread_rows()
                    .is_some_and(|rows| rows.len() == expected)
        }))
    })
}

fn open(fixture: &mut Fixture, session: &Session, case: Option<&str>) -> Result<()> {
    let id = session.id();
    let cached = fixture.read(|view| view.snapshot_thread_tab(&id).is_some_and(|tab| tab.ready()));
    let mut sample = Samples::new()?;
    fixture.update(|view, window, cx| view.select_thread(&id, window, cx))?;
    sample.wait(fixture, "selected thread did not replay", |fixture| {
        ready(fixture, &id)
    })?;
    let ready_ms = ms(sample.elapsed());
    if let Some(case) = case {
        sample.settle(fixture)?;
        let tabs = fixture.read(WorkspaceView::snapshot_tab_count);
        let held = fixture.read(WorkspaceView::loaded_history);
        let rows = list(fixture)?.item_count();
        let pages = if cached { &[][..] } else { newest(session)? };
        sample.finish(
            case,
            "open",
            pages,
            json!({
                "ready_ms": ready_ms, "rows": rows, "loaded_tabs": tabs,
                "held_bytes": held.bytes, "held_entries": held.entries,
            }),
        )?;
    }
    Ok(())
}

fn newest(session: &Session) -> Result<&[Page]> {
    session
        .pages_128
        .get(..1)
        .ok_or_else(|| StageError("missing newest page").into())
}

fn ready(fixture: &mut Fixture, id: &ThreadId) -> Result<bool> {
    let status = fixture.read(|view| {
        view.active_tab()
            .filter(|tab| &tab.info.id == id)
            .map(|tab| (tab.ready(), tab.history.retry().is_some()))
    });
    if status.is_some_and(|(_, retry)| retry) {
        return Err(StageError("newest page was refused").into());
    }
    Ok(status.is_some_and(|(ready, _)| ready))
}

pub(super) fn list(fixture: &mut Fixture) -> Result<ListState> {
    fixture
        .read(|view| view.active_tab().map(|tab| tab.list.clone()))
        .ok_or_else(|| StageError("no active conversation").into())
}

fn switch(data: &Data, sessions: &[Session]) -> Result<()> {
    let mut sample = Samples::new()?;
    let mut fixture = workspace(data)?;
    sample.wait(
        &mut fixture,
        "sidebar did not load all threads",
        |fixture| {
            Ok(fixture.read(|view| {
                view.sidebar_idle()
                    && view
                        .thread_rows()
                        .is_some_and(|rows| rows.len() == sessions.len())
            }))
        },
    )?;
    sample.settle(&mut fixture)?;
    for delta in [-480., -480., -480., 480., 480., 480.] {
        fixture.window(|window, cx| {
            let sidebar = window
                .try_find("thread-sidebar")
                .ok_or(StageError("sidebar did not draw its scroll surface"))?;
            window.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position: sidebar.bounds().center(),
                    delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
                    ..Default::default()
                }),
                cx,
            );
            Ok::<_, StageError>(())
        })??;
        sample.pump(&mut fixture, Duration::ZERO)?;
    }
    sample.finish(
        "switch",
        "sidebar",
        &[],
        json!({"listed_threads": sessions.len()}),
    )?;
    for pass in 1..=2 {
        for session in sessions.iter().take(20) {
            let id = session.id();
            let mut sample = Samples::new()?;
            let before = loaded(&mut fixture, sessions);
            fixture.update(|view, window, cx| view.select_thread(&id, window, cx))?;
            sample.wait(&mut fixture, "switched thread did not replay", |fixture| {
                ready(fixture, &id)
            })?;
            let ready_ms = ms(sample.elapsed());
            sample.settle(&mut fixture)?;
            let after = loaded(&mut fixture, sessions);
            let held = fixture.read(WorkspaceView::loaded_history);
            let pages = if before.contains(&id) {
                &[][..]
            } else {
                newest(session)?
            };
            sample.finish("switch", "select", pages, json!({
                "pass": pass, "thread": session.index, "ready_ms": ready_ms, "loaded": after.len(),
                "evicted": before.iter().filter(|id| !after.contains(id)).count(),
                "held_bytes": held.bytes, "held_entries": held.entries,
            }))?;
        }
    }
    Ok(())
}

fn loaded(fixture: &mut Fixture, sessions: &[Session]) -> Vec<ThreadId> {
    fixture.read(|view| {
        sessions
            .iter()
            .map(Session::id)
            .filter(|id| view.snapshot_thread_tab(id).is_some_and(|tab| tab.ready()))
            .collect()
    })
}

fn find(fixture: &mut Fixture, session: &Session) -> Result<()> {
    find_word(fixture, "newest-page")?;
    press(fixture, "escape")?;
    history::load(fixture, session, false)?;
    fixture.update(|view, _, cx| view.latest_reply(cx))?;
    let matches = find_word(fixture, "whole-thread")?;
    if matches < 100 {
        return Err(StageError("fewer than 100 Find matches").into());
    }
    let mut sample = Samples::new()?;
    let mut moved = 0;
    for _ in 0..100 {
        let before = occurrence(fixture)?;
        press(fixture, "enter")?;
        sample.pump(fixture, Duration::ZERO)?;
        moved += usize::from(occurrence(fixture)? != before);
    }
    sample.settle(fixture)?;
    sample.finish("find", "next", &[], json!({"steps": 100, "moved": moved}))?;
    if moved != 100 {
        return Err(StageError("Find Next did not move on every step").into());
    }
    Ok(())
}

fn occurrence(fixture: &mut Fixture) -> Result<String> {
    fixture
        .read(|view| view.active_tab().map(|tab| tab.conversation.search.count()))
        .ok_or_else(|| StageError("Find has no active thread").into())
}

fn find_word(fixture: &mut Fixture, phase: &str) -> Result<usize> {
    let mut sample = Samples::new()?;
    press(fixture, "cmd-f")?;
    sample.pump(fixture, Duration::ZERO)?;
    press(fixture, "cmd-a")?;
    for text in ["t", "h", "e"] {
        fixture.window(|window, cx| {
            let mut key = Keystroke::parse_with_os(text, cx.platform_info().os)
                .map_err(|_| StageError("invalid Find input"))?;
            key.key_char = Some(text.into());
            window.dispatch_keystroke(key, cx);
            Ok::<_, StageError>(())
        })??;
    }
    sample.settle(fixture)?;
    let count = occurrence(fixture)?;
    let matches = count
        .rsplit_once(" of ")
        .and_then(|(_, count)| count.parse::<usize>().ok())
        .unwrap_or(0);
    sample.finish("find", phase, &[], json!({"matches": matches}))?;
    Ok(matches)
}

fn copy(fixture: &mut Fixture, session: &Session) -> Result<()> {
    use crate::thread_tab::copy_notice::CopyNotice;
    let mut sample = Samples::new()?;
    press(fixture, "cmd-shift-c")?;
    sample.wait(fixture, "Copy thread did not finish", |fixture| {
        Ok(fixture.read(|view| {
            view.active_tab()
                .and_then(|tab| tab.copy_status)
                .is_some_and(|notice| notice != CopyNotice::Copying)
        }))
    })?;
    let copied_ms = ms(sample.elapsed());
    let copied = fixture.read(|view| {
        matches!(
            view.active_tab().and_then(|tab| tab.copy_status),
            Some(CopyNotice::Copied(_))
        )
    });
    sample.settle(fixture)?;
    // TestPlatform keeps this item in memory, independent of the system pasteboard.
    let copied_bytes: usize = fixture.cx.update(|cx| {
        cx.read_from_clipboard()
            .into_iter()
            .flat_map(|clipboard| clipboard.entries)
            .filter_map(|entry| match entry {
                ClipboardEntry::String(text) => Some(text.text().len()),
                _ => None,
            })
            .sum()
    });
    sample.finish(
        "copy",
        "whole-thread",
        &session.pages_512,
        json!({
            "ready_ms": copied_ms, "copied": copied, "clipboard_bytes": copied_bytes,
        }),
    )?;
    if !copied || copied_bytes == 0 {
        return Err(StageError("Copy thread did not write to the test clipboard").into());
    }
    Ok(())
}

fn press(fixture: &mut Fixture, key: &str) -> Result<()> {
    fixture.window(|window, cx| {
        let keystroke = Keystroke::parse_with_os(key, cx.platform_info().os)
            .map_err(|_| StageError("invalid measurement keystroke"))?;
        window.dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        );
        window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
        Ok::<_, StageError>(())
    })??;
    Ok(())
}

fn idle(fixture: &mut Fixture) -> Result<()> {
    Samples::new()?.settle(fixture)?;
    let dispatcher = fixture.cx.background_executor.dispatcher().clone();
    let scheduler = dispatcher
        .as_test()
        .ok_or(StageError("idle requires the test scheduler"))?
        .scheduler();
    let mut sample = Samples::new()?;
    let start = Instant::now();
    let mut timers = 0;
    let mut batches = 0;
    let mut other = 0;
    let mut last_second = 0;
    for frame in 1..=3600 {
        let interval = Duration::from_micros(16_667);
        sleep_until(start + interval * frame);
        scheduler.clock().advance(interval);
        let before = scheduler.pending_task_counts();
        if scheduler.tick() {
            let after = scheduler.pending_task_counts();
            let woken = (after.0 + after.1).saturating_sub(before.0 + before.1);
            timers += woken;
            batches += usize::from(woken != 0);
            other += before.0 + before.1;
            if frame > 3540 {
                last_second += woken;
            }
        }
        sample.pump(fixture, Duration::ZERO)?;
    }
    sample.finish("idle", "one-minute", &[], json!({
        "elapsed_seconds": 60, "timer_wake_batches": batches, "timer_tasks_queued": timers,
        "timer_tasks_in_final_second": last_second, "other_tasks_queued_at_frame_boundary": other,
    }))
}
