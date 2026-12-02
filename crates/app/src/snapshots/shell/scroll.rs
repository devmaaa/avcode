//! Small, deterministic wheel and window changes on a prepared thread log.

use avcode_events::{EngineEvent, StopReason, ThreadEvent, ThreadId, ThreadLogEntry};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ListState, ScrollDelta, point, px, size};

use super::regressions::workspace;
use super::{Fixture, Result};

pub(super) mod terminal;

pub(super) fn verify() -> Result<()> {
    let mut fixture = workspace()?;
    let first = fixture.start("markdown-tour", None)?;
    fixture.wait("the initial mode entry", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().last_seq().is_some())
    })?;
    let list = fixture
        .read(|view| view.active_tab().map(|tab| tab.list.clone()))
        .ok_or("no thread list")?;
    seed(&mut fixture, &first)?;
    wheel_follow(&mut fixture, &list)?;
    grow_tail(&mut fixture, &first, &list)?;
    let anchor = away_from_tail(&mut fixture, &list)?;
    expand_above_anchor(&mut fixture, &first, &list)?;
    let second = fixture.start("markdown-tour", None)?;
    fixture.wait("the second thread’s initial entry", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().last_seq().is_some())
    })?;
    let next_seq = next_entry(&mut fixture)?;
    fixture.open(&first)?;
    if list.logical_scroll_top().item_ix != anchor {
        return Err("switching threads lost the reading position".into());
    }
    let dimensions = size(px(1080.), px(760.));
    fixture.window(|window, _| window.resize(dimensions))?;
    fixture
        .cx
        .simulate_window_scale_factor_change(fixture.window.into(), 1.);
    fixture.frame()?;
    if fixture.window(|window, _| window.viewport_size())? != dimensions
        || list.logical_scroll_top().item_ix != anchor
        || list.is_following_tail()
    {
        return Err("resizing discarded the reading position".into());
    }
    background_replay(&mut fixture, &first, &second, next_seq, &list)?;
    tall_disclosure()
}

fn seed(fixture: &mut Fixture, id: &ThreadId) -> Result<()> {
    let turns = (0..40).flat_map(|index| {
        [
            ThreadEvent::UserMessage {
                text: format!("Review entry {index}"),
            },
            ThreadEvent::ThoughtChunk {
                text: "Reviewing this entry for parity. ".repeat(25),
            },
            ThreadEvent::MessageChunk {
                text: format!("Finished entry {index}."),
            },
            ThreadEvent::TurnEnd {
                failure: None,
                stop_origin: None,
                reason: StopReason::Completed,
                detail: None,
            },
        ]
    });
    publish(fixture, id, turns)
}

fn publish(
    fixture: &mut Fixture,
    id: &ThreadId,
    events: impl IntoIterator<Item = ThreadEvent>,
) -> Result<()> {
    let seq = next_entry(fixture)?;
    let entries = events
        .into_iter()
        .scan(seq, |seq, event| {
            let entry = ThreadLogEntry {
                seq: *seq,
                time_ms: 0,
                event,
            };
            *seq = seq.next();
            Some(EngineEvent::Thread {
                thread: id.clone(),
                entry,
            })
        })
        .collect();
    fixture.update(|view, window, cx| view.apply_batch(entries, window, cx))?;
    fixture.frame().map(|_| ())
}

fn next_entry(fixture: &mut Fixture) -> Result<avcode_events::Seq> {
    fixture
        .read(|view| {
            view.active_tab()
                .and_then(|tab| tab.copy.borrow().last_seq())
        })
        .map(avcode_events::Seq::next)
        .ok_or("no starting sequence".into())
}

fn grow_tail(fixture: &mut Fixture, id: &ThreadId, list: &ListState) -> Result<()> {
    publish(
        fixture,
        id,
        [ThreadEvent::UserMessage {
            text: "Review the rest of the report".into(),
        }],
    )?;
    for line in 0..4 {
        publish(
            fixture,
            id,
            [ThreadEvent::MessageChunk {
                text: format!("Finished another part of the report ({line}).\n\n"),
            }],
        )?;
        if !follows_visible_tail(list) {
            return Err("growing output displaced a reader at the tail".into());
        }
    }
    publish(
        fixture,
        id,
        [ThreadEvent::TurnEnd {
            failure: None,
            stop_origin: None,
            reason: StopReason::Completed,
            detail: None,
        }],
    )
}

fn expand_above_anchor(fixture: &mut Fixture, id: &ThreadId, list: &ListState) -> Result<()> {
    let earlier = fixture
        .read(|view| {
            let tab = view.active_tab()?;
            tab.copy
                .borrow()
                .items()
                .iter()
                .position(|item| matches!(item, crate::thread::Item::Thought { .. }))
        })
        .ok_or("the earlier thought is missing")?;
    let anchor = list.logical_scroll_top();
    fixture.update(|view, _, cx| {
        view.toggle_activity(id, earlier, cx);
        view.toggle_item(id, earlier, cx);
    })?;
    fixture.frame()?;
    if list.logical_scroll_top() != anchor || list.is_following_tail() {
        return Err("expanding a row above the reader displaced the reading position".into());
    }
    Ok(())
}

fn wheel_follow(fixture: &mut Fixture, list: &ListState) -> Result<()> {
    if !follows_visible_tail(list) {
        return Err("prepared turns did not keep the thread at the tail".into());
    }
    // GPUI treats the last pixel as the bottom to absorb fractional layout offsets.
    wheel(fixture, 2.)?;
    if list.is_following_tail() {
        return Err("a small upward wheel movement did not detach from the tail".into());
    }
    fixture.frame()?;
    if list.is_following_tail() {
        return Err("a frame without input put the detached list back on the tail".into());
    }
    wheel(fixture, -24.)?;
    if !follows_visible_tail(list) {
        return Err("a wheel movement back to the bottom did not resume following".into());
    }
    Ok(())
}

fn follows_visible_tail(list: &ListState) -> bool {
    let viewport = list.viewport_bounds();
    let last = list
        .item_count()
        .checked_sub(1)
        .and_then(|index| list.bounds_for_item(index));
    list.is_following_tail()
        && last.is_some_and(|row| {
            row.bottom() > viewport.top() && row.bottom() <= viewport.bottom() + px(1.)
        })
}

fn away_from_tail(fixture: &mut Fixture, list: &ListState) -> Result<usize> {
    // Leave enough material below the anchor for the larger viewport.
    wheel(fixture, 900.)?;
    if list.is_following_tail() {
        return Err("the large wheel movement did not leave the tail".into());
    }
    Ok(list.logical_scroll_top().item_ix)
}

fn wheel(fixture: &mut Fixture, distance: f32) -> Result<()> {
    fixture.window(|window, cx| {
        window.scroll(
            "conversation",
            ScrollDelta::Pixels(point(px(0.), px(distance))),
            cx,
        );
    })
}

fn background_replay(
    fixture: &mut Fixture,
    first: &ThreadId,
    second: &ThreadId,
    next_seq: avcode_events::Seq,
    list: &ListState,
) -> Result<()> {
    let anchor = list.logical_scroll_top();
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![EngineEvent::ThreadReplay {
                request: None,
                thread: second.clone(),
                entries: vec![ThreadLogEntry {
                    seq: next_seq,
                    time_ms: 0,
                    event: ThreadEvent::UserMessage {
                        text: "A restored prompt from earlier".into(),
                    },
                }],
            }],
            window,
            cx,
        );
    })?;
    fixture.frame()?;
    if list.logical_scroll_top() != anchor
        || fixture.read(|view| view.active_tab().is_none_or(|tab| &tab.info.id != first))
        || !fixture.update(|view, window, cx| view.snapshot_composer_focused(window, cx))?
    {
        return Err("a late background replay changed the active thread, position or focus".into());
    }
    Ok(())
}

fn tall_disclosure() -> Result<()> {
    let mut fixture = workspace()?;
    let id = fixture.start("markdown-tour", None)?;
    fixture.wait("the mode for the tall row", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().last_seq().is_some())
    })?;
    publish(
        &mut fixture,
        &id,
        [
            ThreadEvent::UserMessage {
                text: "Review this larger report".into(),
            },
            ThreadEvent::ThoughtChunk {
                text: "Look through each entry before settling on a result. ".repeat(90),
            },
        ],
    )?;
    let item = fixture
        .read(|view| view.active_tab()?.copy.borrow().timeline.active_group())
        .ok_or("the tall row is missing")?;
    fixture.click(("disclose-activity", item))?;
    fixture.frame()?;
    fixture.click(("disclose", item))?;
    fixture.frame()?;
    if !fixture.window(|window, _| {
        window
            .try_find(("disclose", item))
            .is_some_and(|header| header.visible())
    })? {
        return Err("expanding a row taller than the viewport hid its disclosure header".into());
    }
    Ok(())
}
