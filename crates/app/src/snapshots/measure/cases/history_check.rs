//! Exercise both directions through the same page commands as the conversation.

use std::{
    io::{self, Write as _},
    sync::Arc,
    time::Duration,
};

use avcode_engine::{EngineConfig, Script, ThreadLog};
use avcode_events::{EngineEvent, Seq, ThreadEvent, ThreadId, ThreadLogEntry};
use gpui_kit::{
    ListOffset, ListState,
    component::ThemeMode,
    profiler::{FrameEvent, FrameTimingCollector},
    px, size,
};

use super::{CLOCK, end, history::Seed, list, prompt};
use crate::snapshots::{Fixture, Result};
use crate::thread_tab::{HistorySize, WINDOW_BYTES, WINDOW_ENTRIES};

pub(super) fn check() -> Result<()> {
    gpui_kit::profiler::set_trace_enabled(true);
    for long_turn in [false, true] {
        check_walk(long_turn)?;
    }
    check_byte_cache()
}

fn check_byte_cache() -> Result<()> {
    let text = "A generated paragraph.\n\n".repeat(1_700);
    let script = (0..60).fold(Script::new(), |script, _| {
        script.emit(
            Duration::ZERO,
            ThreadEvent::MessageChunk { text: text.clone() },
        )
    });
    let config = EngineConfig::default().script("history-cache-budget", script);
    let mut fixture = Fixture::with_config(config, size(px(670.), px(440.)), ThemeMode::Light)?;
    let first = fixture.start("history-cache-budget", None)?;
    fixture.prompt("Create the first prepared thread")?;
    fixture.wait(
        "the first prepared cache window",
        crate::snapshots::scenes::ended,
    )?;
    let first_size = fixture.read(|view| view.loaded_history().bytes);
    if first_size < 2 * 1024 * 1024 {
        return Err("the prepared cache window did not reach its expected size".into());
    }
    for _ in 0..6 {
        fixture.start("history-cache-budget", None)?;
        fixture.prompt("Create another prepared thread")?;
        fixture.wait(
            "another prepared cache window",
            crate::snapshots::scenes::ended,
        )?;
    }
    if fixture.read(|view| view.snapshot_has_tab(&first) || !view.saved_thread(&first)) {
        return Err("the byte budget did not release the least recently shown thread".into());
    }
    let held = fixture.read(|view| view.loaded_history());
    writeln!(
        io::stdout().lock(),
        "Loaded history byte budget released the oldest copy. {} source bytes retained.",
        held.bytes
    )?;
    Ok(())
}

fn check_walk(long_turn: bool) -> Result<()> {
    let seed = Arc::new(Seed {
        long_turn,
        ..Seed::default()
    });
    let config = EngineConfig::default().log_store(seed.clone());
    let mut fixture = Fixture::with_config(config, size(px(840.), px(620.)), ThemeMode::Light)?;
    let id = fixture.start("markdown-tour", None)?;
    fixture.update(|view, _, cx| {
        view.set_snapshot_clock(|| CLOCK, cx);
        view.unload_active_thread();
    })?;
    fixture.open(&id)?;
    fixture.frame()?;
    let fresh = fixture.read(|view| view.loaded_history());
    let list = list(&mut fixture)?;
    let mut frames = FrameTimingCollector::new();
    let mut stats = Walk::default();
    stats.travel(&mut fixture, &id, &list, true)?;
    if stats.pages < 40
        || fixture.read(|view| view.active_tab().and_then(|tab| tab.history.shown().0))
            != Some(Seq::FIRST)
    {
        return Err(
            "the generated walk did not read at least 40 older pages to the first entry".into(),
        );
    }
    if long_turn {
        append_while_reading(&mut fixture, &id, &seed, &list)?;
    }
    stats.travel(&mut fixture, &id, &list, false)?;
    fixture.update(|view, _, cx| view.latest_reply(cx))?;
    fixture.wait("the newest page", |view| {
        view.active_tab()
            .is_some_and(|tab| !tab.history.waiting() && tab.list.is_following_tail())
    })?;
    let returned = fixture.read(|view| view.loaded_history());
    if !long_turn && fresh != returned {
        return Err(format!(
            "the newest page retained {returned:?}, fresh open retained {fresh:?}"
        )
        .into());
    }
    let saved_last = seed
        .log
        .lock()
        .map_err(|_| "prepared log lock was poisoned")?
        .last_seq();
    if fixture.read(|view| {
        view.active_tab()
            .and_then(|tab| tab.copy.borrow().last_seq())
    }) != saved_last
    {
        return Err("the return to the newest page did not reach the saved tail".into());
    }
    let worst_draw = frames
        .collect_unseen()
        .iter()
        .filter_map(|frame| match frame {
            FrameEvent::Draw(frame) => Some(frame.draw_duration()),
            _ => None,
        })
        .max()
        .ok_or("the history walk did not draw any frames")?;
    let worst_step = fixture.read(|view| {
        view.active_tab()
            .map_or(Duration::ZERO, |tab| tab.history.max_main_step())
    });
    writeln!(
        io::stdout().lock(),
        "History window (long turn {long_turn}): {} pages, {} reduced per load, {} bytes returned, {:.2} ms largest draw, {:.2} ms largest main-thread delivery",
        stats.pages,
        stats.max_reduced,
        returned.bytes,
        worst_draw.as_secs_f64() * 1_000.,
        worst_step.as_secs_f64() * 1_000.
    )?;
    if worst_draw > Duration::from_micros(16_700) || worst_step > Duration::from_millis(8) {
        return Err("history paging exceeded its frame or main-thread delivery budget".into());
    }
    Ok(())
}

#[derive(Default)]
struct Walk {
    pages: usize,
    max_reduced: usize,
}

impl Walk {
    fn travel(
        &mut self,
        fixture: &mut Fixture,
        id: &ThreadId,
        list: &ListState,
        older: bool,
    ) -> Result<()> {
        while fixture.read(|view| {
            view.active_tab().is_some_and(|tab| {
                if older {
                    tab.history.has_older()
                } else {
                    tab.history.has_newer()
                }
            })
        }) {
            self.page(fixture, id, list, older)?;
        }
        Ok(())
    }

    fn page(
        &mut self,
        fixture: &mut Fixture,
        id: &ThreadId,
        list: &ListState,
        older: bool,
    ) -> Result<()> {
        let (before, before_range) = fixture.read(|view| {
            view.active_tab()
                .map_or((0, (None, None, HistorySize::default())), |tab| {
                    (tab.history.reduced(), tab.history.shown())
                })
        });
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
        let anchor = fixture.update(|view, _, cx| {
            let anchor = view.active_tab().and_then(|tab| tab.anchor());
            if older {
                view.load_older_near_top(id, cx);
            } else {
                view.load_newer_near_bottom(id, cx);
            }
            anchor.map(|(seq, offset)| (seq, offset.offset_in_item))
        })?;
        fixture.wait("the requested history page", |view| {
            view.active_tab().is_some_and(|tab| !tab.history.waiting())
        })?;
        let (reduced, range, after) = fixture
            .read(|view| {
                view.active_tab().map(|tab| {
                    let anchor = tab
                        .anchor()
                        .map(|(seq, offset)| (seq, offset.offset_in_item));
                    (
                        tab.history.reduced().saturating_sub(before),
                        tab.history.shown(),
                        anchor,
                    )
                })
            })
            .ok_or("the selected thread disappeared")?;
        check_size(range.2)?;
        if reduced == 0 || reduced > WINDOW_ENTRIES {
            return Err(
                format!("one load reduced {reduced} entries, beyond the retained window").into(),
            );
        }
        if anchor.is_some() && after != anchor {
            return Err(
                format!("paging at step {} (older {older}) moved the reading anchor from {anchor:?} to {after:?}, {before_range:?} to {range:?}", self.pages).into(),
            );
        }
        self.pages += 1;
        self.max_reduced = self.max_reduced.max(reduced);
        Ok(())
    }
}

fn append_while_reading(
    fixture: &mut Fixture,
    id: &ThreadId,
    seed: &Seed,
    list: &ListState,
) -> Result<()> {
    list.scroll_to(ListOffset {
        item_ix: 3,
        offset_in_item: px(2.),
    });
    let before = fixture.read(|view| view.active_tab().and_then(|tab| tab.anchor()));
    let mut entries = vec![prompt("Stream while reading an old page")];
    for index in 0..(WINDOW_ENTRIES * 3) {
        entries.push(ThreadEvent::MessageItem {
            id: format!("live-{index}"),
        });
        entries.push(ThreadEvent::MessageChunk {
            text: "A bounded live reply.".into(),
        });
    }
    entries.push(end());
    for events in entries.chunks(24) {
        let batch = {
            let mut log = seed
                .log
                .lock()
                .map_err(|_| "prepared log lock was poisoned")?;
            let mut seq = log.last_seq().map_or(Seq::FIRST, Seq::next);
            let batch: Vec<_> = events
                .iter()
                .map(|event| {
                    let entry = ThreadLogEntry {
                        seq,
                        time_ms: CLOCK,
                        event: event.clone(),
                    };
                    seq = seq.next();
                    entry
                })
                .collect();
            log.append_batch(&batch)?;
            batch
        };
        fixture.update(|view, window, cx| {
            view.apply_batch(
                vec![EngineEvent::ThreadReplay {
                    request: None,
                    thread: id.clone(),
                    entries: batch,
                }],
                window,
                cx,
            );
        })?;
        if fixture.read(|view| view.active_tab().and_then(|tab| tab.anchor())) != before {
            return Err("live delivery moved a parked reader".into());
        }
        let held = fixture.read(|view| view.loaded_history());
        if held.bytes > 2 * WINDOW_BYTES || held.entries > 2 * WINDOW_ENTRIES {
            return Err("the protected live tail and reader exceeded their combined bounds".into());
        }
    }
    Ok(())
}

fn check_size(size: HistorySize) -> Result<()> {
    if size.entries > WINDOW_ENTRIES || size.bytes > WINDOW_BYTES {
        return Err(format!("the reading window exceeded its limits: {size:?}").into());
    }
    Ok(())
}
