//! Preserve reading and disclosure positions when older entries are prepended.

use std::cell::RefCell;
use std::collections::HashSet;

use avcode_events::Seq;
use gpui_kit::{FollowMode, ListOffset, ListState};

use crate::{conversation::position::Position, thread::Thread};

pub(super) fn anchor(copy: &Thread, list: &ListState) -> Option<(Seq, ListOffset)> {
    let offset = list.logical_scroll_top();
    identify(copy, offset)
}

pub(super) fn identify(copy: &Thread, offset: ListOffset) -> Option<(Seq, ListOffset)> {
    let &item = copy.timeline.rows().get(offset.item_ix)?;
    Some((copy.item_seq(item)?, offset))
}

pub(super) fn move_offset(copy: &Thread, anchor: Option<(Seq, ListOffset)>) -> Option<ListOffset> {
    let (seq, mut offset) = anchor?;
    offset.item_ix = copy
        .item_at_seq(seq)
        .and_then(|item| copy.timeline.row(item))?;
    Some(offset)
}

pub(super) fn restore(
    copy: &Thread,
    list: &ListState,
    anchor: Option<(Seq, ListOffset)>,
    tail: bool,
) {
    if tail {
        list.set_follow_mode(FollowMode::Tail);
    } else if let Some(offset) = move_offset(copy, anchor) {
        list.scroll_to(offset);
    }
}

pub(super) fn remap(
    previous: &Thread,
    copy: &Thread,
    position: &mut Position,
    expanded: &RefCell<HashSet<usize>>,
) {
    let map = |old| previous.item_seq(old).and_then(|seq| copy.item_at_seq(seq));
    for set in [expanded, &position.expanded_activity] {
        let new = set.borrow().iter().copied().filter_map(map).collect();
        set.replace(new);
    }
    position
        .focused_item
        .set(position.focused_item.get().and_then(map));
    position.delegation_preview = position.delegation_preview.and_then(map);
    position.search.reindex(copy.items(), map);
}
