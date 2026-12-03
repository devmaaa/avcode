use std::time::{Duration, Instant};

use avcode_engine::stress_data::NEEDLE;
use gpui_kit::{ClipboardEntry, ClipboardItem};
use serde_json::json;

use super::*;
use crate::thread_tab::copy_notice::CopyNotice;
use crate::view::WorkspaceView;

/// The short run's thread fits one loaded window: Find counts every match
/// and Copy copies the whole thread. The full run's thread does not: Find
/// counts the loaded part and says so, and Copy refuses with the clipboard
/// untouched (the decided behaviour, ADR 0017), still reporting its peak.
pub(super) fn run(entries: usize, short: bool) -> Result<()> {
    let data = Data::new()?;
    let growth = data.seed(&[session(entries, !short)], !short, false)?;
    let connection = sqlite(&data)?;
    let id = Data::id(0);
    let (mut fixture, _) = setup(&data, Script::new())?;
    fixture.open(&id)?;
    let whole = short;
    let find_ok = find(&mut fixture, entries, growth.matches, whole)?;
    let copy_ok = copy(
        &mut fixture,
        entries,
        &id,
        &connection,
        (growth.matches, whole),
    )?;
    verify(
        find_ok,
        if whole {
            "Find did not count every match of a thread that fits one window"
        } else {
            "Find did not count the loaded part only and say so"
        },
    )?;
    verify(
        copy_ok,
        if whole {
            "Copy did not copy the whole thread"
        } else {
            "Copy did not refuse a thread too large to copy, or changed the clipboard"
        },
    )
}

fn find(fixture: &mut Fixture, entries: usize, expected: usize, whole: bool) -> Result<bool> {
    let rss_before = process_memory()?.0;
    let started = Instant::now();
    fixture.update(|view, window, cx| view.open_search(window, cx))?;
    fixture.window(|window, cx| window.input(NEEDLE, cx))?;
    fixture.frame()?;
    let elapsed_ms = ms(started.elapsed());
    let (rss_after, rss_peak) = process_memory()?;
    let (count_text, unsearched) = fixture
        .read(|view| {
            view.active_tab()
                .map(|tab| (tab.conversation.search.count(), tab.history.unsearched()))
        })
        .ok_or("Find closed during the query")?;
    let labelled = fixture.window(|window, _| window.try_find("thread-search-scope").is_some())?;
    let matches = count_text
        .rsplit_once(" of ")
        .and_then(|(_, count)| count.parse::<usize>().ok())
        .unwrap_or(0);
    emit(
        &json!({"case": "find", "entries": entries, "elapsed_ms": elapsed_ms,
        "expected": expected, "matches": matches, "rss_before": rss_before, "rss_after": rss_after,
        "process_peak_rss": rss_peak, "count_text": count_text,
        "unsearched": unsearched.map(|scope| scope.note()), "scope_shown": labelled}),
    )?;
    fixture.update(|view, window, cx| view.close_search(window, cx))?;
    Ok(if whole {
        matches == expected && unsearched.is_none() && !labelled
    } else {
        (1..expected).contains(&matches) && unsearched.is_some() && labelled
    })
}

fn copy(
    fixture: &mut Fixture,
    entries: usize,
    id: &ThreadId,
    connection: &Connection,
    (expected, whole): (usize, bool),
) -> Result<bool> {
    const BEFORE: &str = "the clipboard before Copy thread";
    WorkspaceView::snapshot_trace_replay();
    fixture
        .cx
        .update(|cx| crate::clipboard::write(cx, ClipboardItem::new_string(BEFORE.into())));
    let (rss_before, peak_before) = process_memory()?;
    let started = Instant::now();
    press(fixture, "cmd-shift-c")?;
    let (status, peak_sampled) = wait_copy(fixture)?;
    let elapsed_ms = ms(started.elapsed());
    let (read_entries, read_bytes) = history::replay_bytes(connection, id)?;
    let (rss_after, rss_peak) = process_memory()?;
    let (clipboard_bytes, matches, untouched) = fixture.cx.update(|cx| {
        let item = cx.read_from_clipboard();
        let untouched = item.as_ref().and_then(ClipboardItem::text).as_deref() == Some(BEFORE);
        let (bytes, matches) =
            item.into_iter()
                .flat_map(|item| item.entries)
                .fold((0, 0), |(bytes, count), entry| match entry {
                    ClipboardEntry::String(text) => (
                        bytes + text.text().len(),
                        count + text.text().matches(NEEDLE).count(),
                    ),
                    _ => (bytes, count),
                });
        (bytes, matches, untouched)
    });
    emit(&json!({
        "case": "copy", "entries": entries, "elapsed_ms": elapsed_ms,
        "read_entries": read_entries, "read_bytes": read_bytes, "clipboard_bytes": clipboard_bytes,
        "message": status.words(), "matches": matches, "expected": expected,
        "clipboard_untouched": untouched,
        "rss_before": rss_before, "rss_after": rss_after, "peak_sampled_rss": peak_sampled,
        "peak_sampled_rss_growth": peak_sampled.saturating_sub(rss_before),
        "process_peak_before": peak_before, "process_peak_rss": rss_peak,
    }))?;
    Ok(if whole {
        clipboard_bytes <= CACHE_BYTES
            && matches!(status, CopyNotice::Copied(_))
            && matches == expected
    } else {
        status == CopyNotice::TooLarge && untouched
    })
}

fn wait_copy(fixture: &mut Fixture) -> Result<(CopyNotice, u64)> {
    let deadline = Instant::now() + Duration::from_secs(150);
    let mut peak = 0;
    loop {
        fixture.cx.run_until_parked();
        fixture.window(|window, cx| window.simulate_next_frame(cx))?;
        peak = peak.max(process_memory()?.0);
        if let Some(status) = fixture.read(|view| {
            view.active_tab()
                .and_then(|tab| tab.copy_status)
                .filter(|notice| *notice != CopyNotice::Copying)
        }) {
            return Ok((status, peak));
        }
        verify(Instant::now() < deadline, "Copy did not finish")?;
        std::thread::sleep(Duration::from_millis(2));
    }
}
