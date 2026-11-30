//! Determine when an append changes the currently displayed reading position.

use std::time::{SystemTime, UNIX_EPOCH};

use super::ThreadTab;
use crate::thread::Item;

impl ThreadTab {
    pub(crate) fn display_elapsed(&self) -> Option<u64> {
        let copy = self.copy.borrow();
        copy.timeline.elapsed.or_else(|| {
            let started = self.running().then(|| copy.timeline.started()).flatten()?;
            let time = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            let now = u64::try_from(time.as_millis()).unwrap_or(u64::MAX);
            Some(now.saturating_sub(started))
        })
    }

    /// The first off-screen chunk still paints the New reply button. Later
    /// appends can wait for the next scroll or a change to the elapsed label.
    pub(crate) fn can_defer_offscreen_reply(&self) -> bool {
        if self.list.is_following_tail()
            || !self.conversation.new_reply.get()
            || self.conversation.search.open
            || self.native.is_some()
            || self.conversation.drawn_elapsed_second.get()
                != self.display_elapsed().map(|elapsed| elapsed / 1000)
        {
            return false;
        }

        let copy = self.copy.borrow();
        let Some(Item::Message { .. }) = copy.items().last() else {
            return false;
        };
        let Some(row) = copy.timeline.row(copy.items().len() - 1) else {
            return false;
        };
        let viewport = self.list.viewport_bounds();
        row > self.list.logical_scroll_top().item_ix
            && viewport.size.height > gpui_kit::px(0.)
            && self
                .list
                .bounds_for_item(row)
                .is_none_or(|bounds| bounds.top() >= viewport.bottom())
    }
}
