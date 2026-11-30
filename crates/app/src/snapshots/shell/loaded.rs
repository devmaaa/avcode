//! Reopening an evicted thread restores its reading anchor through real replay.

use avcode_events::{EngineEvent, Seq, ThreadEvent, ThreadLogEntry};
use gpui_kit::ListOffset;

use super::{Result, regressions};
use crate::snapshots::scenes;

pub(super) fn verify() -> Result<()> {
    quiet_background_thread()?;
    reading_anchor()
}

fn reading_anchor() -> Result<()> {
    let mut fixture = regressions::workspace()?;
    let first = fixture.start("long-thread", None)?;
    scenes::history(&mut fixture)?;
    fixture.update(|view, _, _| {
        if let Some(tab) = view.active_tab() {
            tab.list.pause_following_tail();
            tab.list.scroll_to(ListOffset {
                item_ix: 21,
                offset_in_item: gpui_kit::px(4.),
            });
        }
    })?;
    fixture.frame()?;
    let saved = fixture
        .read(|view| view.active_tab().and_then(|tab| tab.anchor()))
        .ok_or("missing initial reading anchor")?;
    for _ in 0..16 {
        fixture.start("markdown-tour", None)?;
    }
    if fixture.read(|view| view.snapshot_has_tab(&first) || !view.saved_thread(&first)) {
        return Err("eviction did not retain only the saved thread row".into());
    }
    fixture.open(&first)?;
    fixture.wait("the evicted thread's reading anchor to replay", |view| {
        view.active_tab()
            .and_then(|tab| tab.anchor())
            .is_some_and(|(seq, offset)| {
                seq == saved.0 && offset.offset_in_item == saved.1.offset_in_item
            })
    })
}

fn quiet_background_thread() -> Result<()> {
    let mut fixture = regressions::workspace()?;
    let background = fixture.start("markdown-tour", None)?;
    fixture.start("markdown-tour", None)?;
    fixture.frame()?;
    fixture.frame()?;
    let seq = fixture.read(|view| {
        view.snapshot_thread_tab(&background)
            .and_then(|tab| tab.copy.borrow().last_seq())
            .map_or(Seq::FIRST, Seq::next)
    });
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![EngineEvent::Thread {
                thread: background.clone(),
                entry: ThreadLogEntry {
                    seq,
                    time_ms: 0,
                    event: ThreadEvent::MessageChunk {
                        text: "Background reply".into(),
                    },
                },
            }],
            window,
            cx,
        );
    })?;
    let received = fixture.read(|view| {
        view.snapshot_thread_tab(&background)
            .is_some_and(|tab| tab.copy.borrow().last_seq() == Some(seq))
    });
    if !received || fixture.window(|window, cx| window.simulate_next_frame(cx))? != 0 {
        return Err("background thread streaming disturbed the visible thread".into());
    }
    Ok(())
}
