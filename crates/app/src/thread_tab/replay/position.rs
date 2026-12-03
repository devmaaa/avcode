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

/// Keep measurements for the common sequence range. A boundary can change
/// a retained row, for example when a tool settles or an answer is corrected.
pub(super) fn splice(previous: &Thread, copy: &Thread, list: &ListState) {
    let old = previous.timeline.rows();
    let new = copy.timeline.rows();
    if old.len() != list.item_count() {
        list.reset(new.len());
        return;
    }
    let keys = |thread: &Thread, rows: &[usize]| {
        rows.iter()
            .map(|&item| thread.item_seq(item))
            .collect::<Vec<_>>()
    };
    let old_keys = keys(previous, old);
    let new_keys = keys(copy, new);
    let old_start = old_keys.partition_point(|seq| Some(seq) < new_keys.first());
    let new_start = new_keys.partition_point(|seq| Some(seq) < old_keys.first());
    let overlap = old_keys[old_start..]
        .iter()
        .zip(&new_keys[new_start..])
        .take_while(|(old, new)| old == new)
        .count();
    if overlap == 0 {
        list.splice(0..old.len(), new.len());
        return;
    }
    let old_end = old_start + overlap;
    let new_end = new_start + overlap;
    if old_end != old.len() || new_end != new.len() {
        list.splice(old_end..old.len(), new.len() - new_end);
    }
    if old_start != 0 || new_start != 0 {
        list.splice(0..old_start, new_start);
    }
    for offset in 0..overlap {
        let before = old[old_start + offset];
        let after = new[new_start + offset];
        if offset == 0 || offset + 1 == overlap || !same_row(previous, before, copy, after) {
            let row = new_start + offset;
            list.remeasure_items(row..row + 1);
        }
    }
}

fn same_row(previous: &Thread, old: usize, copy: &Thread, new: usize) -> bool {
    if previous.items()[old] != copy.items()[new]
        || previous.reply_metadata(old) != copy.reply_metadata(new)
        || previous.timeline.rule(old) != copy.timeline.rule(new)
        || !previous.native.at(old).is_empty()
        || !copy.native.at(new).is_empty()
    {
        return false;
    }
    if let crate::thread::Item::Message { text } = &copy.items()[new]
        && previous.answers.display_parts(old, text) != copy.answers.display_parts(new, text)
    {
        return false;
    }
    match (previous.timeline.group(old), copy.timeline.group(new)) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            left.label == right.label
                && left.items.len() == right.items.len()
                && left.items.iter().zip(&right.items).all(|(&old, &new)| {
                    previous.item_seq(old) == copy.item_seq(new)
                        && previous.items()[old] == copy.items()[new]
                })
        }
        _ => false,
    }
}

pub(super) fn remap(
    previous: &Thread,
    copy: &Thread,
    position: &mut Position,
    expanded: &RefCell<HashSet<usize>>,
) {
    let locate = |seq| {
        copy.item_at_seq(seq)
            .filter(|&item| copy.item_seq(item) == Some(seq))
    };
    let map = |old| previous.item_seq(old).and_then(locate);
    for (set, remembered) in [
        (expanded, &position.open_items),
        (&*position.expanded_activity, &position.open_groups),
    ] {
        let new = set
            .borrow()
            .iter()
            .copied()
            .filter_map(map)
            .chain(remembered.sequences().filter_map(locate))
            .collect();
        set.replace(new);
    }
    position
        .focused_item
        .set(position.focused_item.get().and_then(map));
    position.delegation_preview = position.delegation_preview.and_then(map);
    position.search.reindex(copy, map);
}
