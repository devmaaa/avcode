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
    let pages = &session.pages_128;
    let list = super::scenarios::list(fixture)?;
    let mut passed = 0;
    for group in pages.iter().rev().collect::<Vec<_>>().chunks(GROUP) {
        let mut sample = Samples::new()?;
        for page in group {
            if let Some(seq) = page.last {
                let item = fixture
                    .read(|view| view.active_tab()?.copy.borrow().item_at_seq(seq))
                    .ok_or(StageError(
                        "return page sequence was outside the loaded thread",
                    ))?;
                fixture.update(|_, _, cx| {
                    list.scroll_to(ListOffset {
                        item_ix: item,
                        offset_in_item: px(0.),
                    });
                    cx.notify();
                })?;
                sample.pump(fixture, Duration::ZERO)?;
            }
        }
        passed += group.len();
        let operation_ms = ms(sample.elapsed());
        sample.settle(fixture)?;
        sample.finish(
            "history",
            "return",
            &[],
            json!({
                "pages_traversed": passed, "rows": list.item_count(), "operation_ms": operation_ms,
            }),
        )?;
    }
    let mut sample = Samples::new()?;
    fixture.update(|view, _, cx| view.latest_reply(cx))?;
    sample.settle(fixture)?;
    let following = list.is_following_tail();
    sample.finish("history", "tail", &[], json!({"tail_following": following}))?;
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
    let mut entries_in_window = session.pages_128[0].entries;
    for group in pages.chunks(GROUP) {
        let mut sample = Samples::new()?;
        let mut replayed = 0;
        let mut anchor_preserved = 0;
        for page in group {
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
            entries_in_window += page.entries;
            replayed += entries_in_window;
            anchor_preserved += usize::from(anchor.is_some() && anchor == after);
        }
        if report {
            let operation_ms = ms(sample.elapsed());
            sample.settle(fixture)?;
            sample.finish("history", "older", group, json!({
                "older_pages": passed, "entries_in_window": entries_in_window, "replayed_entries": replayed,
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
