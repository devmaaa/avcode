//! Follow the normal older-page request and return through the same sequence ranges.

use std::time::Duration;

use avcode_engine::session_measure::Session;
use gpui_kit::{ListOffset, px};
use serde_json::json;

use super::samples::{Samples, ms};
use super::{Result, StageError};
use crate::snapshots::Fixture;

const GROUP: usize = 10;

pub(super) fn play(fixture: &mut Fixture, session: &Session) -> Result<()> {
    load(fixture, session, true)?;
    let list = super::scenarios::list(fixture)?;
    let id = session.id();
    let mut passed = 0;
    while fixture.read(|view| view.active_tab().is_some_and(|tab| tab.history.has_newer())) {
        let mut sample = Samples::new()?;
        let before = fixture.read(|view| view.active_tab().map_or(0, |tab| tab.history.reduced()));
        for _ in 0..GROUP {
            if !fixture.read(|view| view.active_tab().is_some_and(|tab| tab.history.has_newer())) {
                break;
            }
            let end = fixture.read(|view| view.active_tab().and_then(|tab| tab.history.shown().1));
            fixture.update(|view, _, cx| {
                list.scroll_to(ListOffset {
                    item_ix: list.item_count().saturating_sub(2),
                    offset_in_item: px(0.),
                });
                view.load_newer_near_bottom(&id, cx);
            })?;
            sample.wait(fixture, "newer page stalled", |fixture| {
                Ok(
                    fixture
                        .read(|view| view.active_tab().is_some_and(|tab| !tab.history.waiting())),
                )
            })?;
            let next = fixture.read(|view| view.active_tab().and_then(|tab| tab.history.shown().1));
            if next <= end {
                return Err(StageError("a newer page did not advance its cursor").into());
            }
            passed += 1;
        }
        let after = fixture.read(|view| view.active_tab().map_or(0, |tab| tab.history.reduced()));
        let held = fixture.read(crate::view::WorkspaceView::loaded_history);
        sample.settle(fixture)?;
        sample.finish(
            "history",
            "return",
            &[],
            json!({
                "pages_traversed": passed, "rows": list.item_count(),
                "replayed_entries": after - before, "held_bytes": held.bytes,
                "entries_in_window": held.entries
            }),
        )?;
    }
    let mut sample = Samples::new()?;
    fixture.update(|view, _, cx| view.latest_reply(cx))?;
    sample.wait(fixture, "newest page stalled", |fixture| {
        Ok(fixture.read(|view| view.active_tab().is_some_and(|tab| !tab.history.waiting())))
    })?;
    sample.settle(fixture)?;
    let following = list.is_following_tail();
    let held = fixture.read(crate::view::WorkspaceView::loaded_history);
    sample.finish(
        "history",
        "tail",
        &[],
        json!({
            "tail_following": following, "held_bytes": held.bytes, "entries_in_window": held.entries
        }),
    )?;
    if !following {
        return Err(StageError("return to tail did not resume following").into());
    }
    Ok(())
}

pub(super) fn load(fixture: &mut Fixture, session: &Session, report: bool) -> Result<()> {
    let id = session.id();
    let list = super::scenarios::list(fixture)?;
    let pages = session
        .pages_128
        .get(1..)
        .ok_or(StageError("missing newest page plan"))?;
    let mut passed = 0;
    for group in pages.chunks(GROUP) {
        let mut sample = Samples::new()?;
        let before = fixture.read(|view| view.active_tab().map_or(0, |tab| tab.history.reduced()));
        let mut anchor_preserved = 0;
        for _ in group {
            let anchor = fixture.update(|view, _, cx| {
                list.scroll_to(ListOffset {
                    item_ix: 0,
                    offset_in_item: px(0.),
                });
                let anchor = view
                    .active_tab()
                    .and_then(|tab| tab.anchor())
                    .map(|(seq, offset)| (seq, offset.offset_in_item));
                view.load_older_near_top(&id, cx);
                anchor
            })?;
            sample.wait(fixture, "older page stalled", |fixture| {
                Ok(
                    fixture
                        .read(|view| view.active_tab().is_some_and(|tab| !tab.history.waiting())),
                )
            })?;
            let (older, retry, after) = fixture
                .read(|view| {
                    view.active_tab().map(|tab| {
                        (
                            tab.history.has_older(),
                            tab.history.retry().is_some(),
                            tab.anchor()
                                .map(|(seq, offset)| (seq, offset.offset_in_item)),
                        )
                    })
                })
                .ok_or(StageError("thread closed during older paging"))?;
            passed += 1;
            if retry || older != (passed < pages.len()) {
                return Err(StageError(
                    "an older page was refused or the measured page plan changed",
                )
                .into());
            }
            anchor_preserved += usize::from(anchor.is_some() && anchor == after);
        }
        if report {
            let operation_ms = ms(sample.elapsed());
            let held = fixture.read(crate::view::WorkspaceView::loaded_history);
            let reduced =
                fixture.read(|view| view.active_tab().map_or(0, |tab| tab.history.reduced()));
            sample.settle(fixture)?;
            sample.finish("history", "older", group, json!({
                "older_pages": passed, "entries_in_window": held.entries, "replayed_entries": reduced - before,
                "held_bytes": held.bytes,
                    "anchor_preserved": anchor_preserved, "rows": list.item_count(), "operation_ms": operation_ms,
            }))?;
        }
    }
    let mut sample = Samples::new()?;
    fixture.update(|_, _, cx| {
        list.scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        });
        cx.notify();
    })?;
    sample.pump(fixture, Duration::ZERO)?;
    let top = list.logical_scroll_top().item_ix;
    if report {
        sample.finish("history", "first", &[], json!({"top_row": top}))?;
    }
    if top != 0 {
        return Err(StageError("history did not reach the first row").into());
    }
    Ok(())
}
