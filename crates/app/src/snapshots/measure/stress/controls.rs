use std::time::{Duration, Instant};

use avcode_engine::stress_data::NEEDLE;
use gpui_kit::ClipboardEntry;
use serde_json::json;

use super::*;
use crate::thread_tab::copy_notice::CopyNotice;
use crate::view::WorkspaceView;

pub(super) fn run(entries: usize, short: bool) -> Result<()> {
    let data = Data::new()?;
    let growth = data.seed(&[session(entries, !short)], !short, false)?;
    let connection = sqlite(&data)?;
    let id = Data::id(0);
    let (mut fixture, _) = setup(&data, Script::new())?;
    fixture.open(&id)?;
    let find_ok = find(&mut fixture, entries, growth.matches)?;
    let copy_ok = copy(&mut fixture, entries, &id, &connection, growth.matches)?;
    verify(
        find_ok && copy_ok,
        "Find or Copy did not meet its full-thread bound",
    )
}

fn find(fixture: &mut Fixture, entries: usize, expected: usize) -> Result<bool> {
    let rss_before = process_memory()?.0;
    let started = Instant::now();
    fixture.update(|view, window, cx| view.open_search(window, cx))?;
    fixture.window(|window, cx| window.input(NEEDLE, cx))?;
    fixture.frame()?;
    let elapsed_ms = ms(started.elapsed());
    let (rss_after, rss_peak) = process_memory()?;
    let count_text = fixture
        .read(|view| view.active_tab().map(|tab| tab.conversation.search.count()))
        .ok_or("Find closed during the query")?;
    let matches = count_text
        .rsplit_once(" of ")
        .and_then(|(_, count)| count.parse::<usize>().ok())
        .unwrap_or(0);
    emit(
        &json!({"case": "find", "entries": entries, "elapsed_ms": elapsed_ms,
        "expected": expected, "matches": matches, "rss_before": rss_before, "rss_after": rss_after,
        "process_peak_rss": rss_peak, "count_text": count_text}),
    )?;
    fixture.update(|view, window, cx| view.close_search(window, cx))?;
    Ok(matches == expected)
}

fn copy(
    fixture: &mut Fixture,
    entries: usize,
    id: &ThreadId,
    connection: &Connection,
    expected: usize,
) -> Result<bool> {
    WorkspaceView::snapshot_trace_replay();
    let (rss_before, peak_before) = process_memory()?;
    let started = Instant::now();
    press(fixture, "cmd-shift-c")?;
    let (status, peak_sampled) = wait_copy(fixture)?;
    let elapsed_ms = ms(started.elapsed());
    let (read_entries, read_bytes) = history::replay_bytes(connection, id)?;
    let (rss_after, rss_peak) = process_memory()?;
    let (clipboard_bytes, matches) = fixture.cx.update(|cx| {
        cx.read_from_clipboard()
            .into_iter()
            .flat_map(|item| item.entries)
            .fold((0, 0), |(bytes, count), entry| match entry {
                ClipboardEntry::String(text) => (
                    bytes + text.text().len(),
                    count + text.text().matches(NEEDLE).count(),
                ),
                _ => (bytes, count),
            })
    });
    emit(&json!({
        "case": "copy", "entries": entries, "elapsed_ms": elapsed_ms,
        "read_entries": read_entries, "read_bytes": read_bytes, "clipboard_bytes": clipboard_bytes,
        "message": status.words(), "matches": matches, "expected": expected,
        "rss_before": rss_before, "rss_after": rss_after, "peak_sampled_rss": peak_sampled,
        "process_peak_before": peak_before, "process_peak_rss": rss_peak,
    }))?;
    Ok(clipboard_bytes <= CACHE_BYTES
        && matches!(status, CopyNotice::Copied(_))
        && matches == expected)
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
