use std::time::Instant;

use avcode_events::Seq;
use rusqlite::params;
use serde_json::json;

use super::*;
use crate::view::WorkspaceView;

pub(super) fn run(entries: usize, walk: bool, short: bool) -> Result<()> {
    let data = Data::new()?;
    let id = Data::id(0);
    let growth = data.seed(&[session(entries, !short)], true, !short)?;
    if !short {
        emit(&json!({"case": "growth", "measure": growth}))?;
    }
    let connection = sqlite(&data)?;
    let engine_start = Instant::now();
    let (mut fixture, _) = setup(&data, Script::new())?;
    let engine_ms = ms(engine_start.elapsed());
    fixture.wait("the initial listing", |view| view.saved_thread(&id))?;
    let (rss_before, _) = process_memory()?;
    WorkspaceView::snapshot_trace_replay();
    let start = Instant::now();
    fixture.open(&id)?;
    let open_ms = ms(start.elapsed());
    let received = replay_bytes(&connection, &id)?;
    let held = fixture.read(WorkspaceView::loaded_history);
    let (rss_after, rss_peak) = process_memory()?;
    emit(&json!({
        "case": "open", "entries": entries, "open_ms": open_ms,
        "engine_and_window_ms": engine_ms, "read_entries": received.0, "read_bytes": received.1,
        "held_entries": held.entries, "held_bytes": held.bytes,
        "rss_before": rss_before, "rss_after": rss_after, "process_peak_rss": rss_peak,
    }))?;
    verify(
        tail(&mut fixture, &id) == Some(Seq(entries as u64)),
        "open did not reach the saved tail",
    )?;
    verify(
        held.entries <= WINDOW_ENTRIES && held.bytes <= WINDOW_BYTES,
        "open exceeded the history window",
    )?;
    if walk {
        travel(&mut fixture, &connection, &id, entries, short)?;
    }
    Ok(())
}

fn travel(
    fixture: &mut Fixture,
    connection: &Connection,
    id: &ThreadId,
    entries: usize,
    short: bool,
) -> Result<()> {
    let mut totals = Walk::default();
    let list = list(fixture)?;
    for older in [true, false] {
        while has_page(fixture, older) {
            let sample = page(fixture, id, &list, older)?;
            let (read_entries, read_bytes) = replay_bytes(connection, id)?;
            totals.note(&sample, read_entries, read_bytes);
            emit(&json!({
                "case": "page", "entries": entries, "older": older, "step": totals.pages,
                "reduced": sample.reduced, "read_entries": read_entries, "read_bytes": read_bytes,
                "shown_entries": sample.shown.entries, "shown_bytes": sample.shown.bytes,
                "held_entries": sample.held.entries, "held_bytes": sample.held.bytes,
                "elapsed_ms": sample.elapsed_ms, "anchor_same": sample.anchor_same,
                "before_anchor": sample.before_anchor, "after_anchor": sample.after_anchor,
                "rss": process_memory()?.0,
            }))?;
            if totals.pages > entries.div_ceil(64) * 4 + 20 {
                return Err("the generated walk did not advance".into());
            }
        }
        if older {
            verify(
                fixture.read(|view| view.active_tab().and_then(|tab| tab.history.shown().0))
                    == Some(Seq::FIRST),
                "the oldest page did not reach the first entry",
            )?;
        }
    }
    emit(&json!({"case": "walk", "entries": entries, "measure": totals}))?;
    verify(
        short || totals.anchor_misses == 0,
        "paging moved a reading anchor",
    )?;
    verify(
        totals.window_violations == 0,
        "paging exceeded a history or aggregate bound",
    )?;
    verify(
        fixture.read(|view| view.active_tab().and_then(|tab| tab.history.shown().1))
            == Some(Seq(entries as u64)),
        "walk did not return to the saved tail",
    )
}

pub(super) fn has_page(fixture: &mut Fixture, older: bool) -> bool {
    fixture.read(|view| {
        view.active_tab().is_some_and(|tab| {
            if older {
                tab.history.has_older()
            } else {
                tab.history.has_newer()
            }
        })
    })
}

struct Page {
    anchor_same: bool,
    before_anchor: Option<(u64, f32)>,
    after_anchor: Option<(u64, f32)>,
    reduced: usize,
    shown: crate::thread_tab::HistorySize,
    held: crate::thread_tab::HistorySize,
    elapsed_ms: f64,
}

fn page(fixture: &mut Fixture, id: &ThreadId, list: &ListState, older: bool) -> Result<Page> {
    list.pause_following_tail();
    list.scroll_to(ListOffset {
        item_ix: if older {
            2
        } else {
            list.item_count().saturating_sub(10)
        },
        offset_in_item: px(2.),
    });
    fixture.frame()?;
    let before = fixture.read(|view| view.active_tab().map_or(0, |tab| tab.history.reduced()));
    let mark = anchor(fixture);
    WorkspaceView::snapshot_trace_replay();
    let start = Instant::now();
    fixture.update(|view, _, cx| {
        if older {
            view.load_older_near_top(id, cx);
        } else {
            view.load_newer_near_bottom(id, cx);
        }
    })?;
    fixture.wait("a generated history page", |view| {
        view.active_tab().is_some_and(|tab| !tab.history.waiting())
    })?;
    let elapsed_ms = ms(start.elapsed());
    let (reduced, shown) = fixture
        .read(|view| {
            view.active_tab().map(|tab| {
                (
                    tab.history.reduced().saturating_sub(before),
                    tab.history.shown().2,
                )
            })
        })
        .ok_or("the thread closed during paging")?;
    let position = |(seq, offset): (Seq, ListOffset)| (seq.0, f32::from(offset.offset_in_item));
    let before_anchor = mark.map(position);
    let after_anchor = anchor(fixture).map(position);
    Ok(Page {
        anchor_same: before_anchor.is_some() && before_anchor == after_anchor,
        before_anchor,
        after_anchor,
        reduced,
        shown,
        held: fixture.read(WorkspaceView::loaded_history),
        elapsed_ms,
    })
}

pub(super) fn replay_bytes(connection: &Connection, id: &ThreadId) -> Result<(usize, i64)> {
    let mut query = connection.prepare_cached(
        "SELECT COALESCE(sum(coalesce(decoded_bytes, octet_length(event_json))), 0) FROM thread_log
         WHERE thread_id = ?1 AND seq BETWEEN ?2 AND ?3",
    )?;
    WorkspaceView::snapshot_take_replay().into_iter().try_fold(
        (0, 0),
        |(entries, bytes), (first, last, count)| {
            let more = match (first, last) {
                (Some(first), Some(last)) => query
                    .query_row(params![id.as_str(), first.0 as i64, last.0 as i64], |row| {
                        row.get::<_, i64>(0)
                    })?,
                _ => 0,
            };
            Ok((entries + count, bytes + more))
        },
    )
}

#[derive(Default, Serialize)]
struct Walk {
    pages: usize,
    anchor_misses: usize,
    window_violations: usize,
    reduced: usize,
    reduced_max: usize,
    read_entries: usize,
    read_bytes: i64,
    shown_bytes_max: usize,
    held_bytes_max: usize,
    held_entries_max: usize,
    worst_ms: f64,
}

impl Walk {
    fn note(&mut self, page: &Page, read_entries: usize, read_bytes: i64) {
        self.pages += 1;
        self.anchor_misses += usize::from(!page.anchor_same);
        self.window_violations += usize::from(
            page.shown.entries > WINDOW_ENTRIES
                || page.shown.bytes > WINDOW_BYTES
                || page.held.bytes > CACHE_BYTES,
        );
        self.reduced += page.reduced;
        self.reduced_max = self.reduced_max.max(page.reduced);
        self.read_entries += read_entries;
        self.read_bytes += read_bytes;
        self.shown_bytes_max = self.shown_bytes_max.max(page.shown.bytes);
        self.held_bytes_max = self.held_bytes_max.max(page.held.bytes);
        self.held_entries_max = self.held_entries_max.max(page.held.entries);
        self.worst_ms = self.worst_ms.max(page.elapsed_ms);
    }
}
