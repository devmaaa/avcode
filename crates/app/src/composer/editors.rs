//! Retain recent editors and keep the lightweight viewport of older drafts.

use std::collections::VecDeque;
use std::ops::Range;

use avcode_events::ThreadId;
use gpui_kit::component::input::TextareaState;
use gpui_kit::{Context, Pixels, Point};

const RETAINED_UNDO_HISTORIES: usize = 24;

#[derive(Debug, Default)]
pub(crate) struct Cursor {
    selection: Range<usize>,
    reversed: bool,
    scroll: Point<Pixels>,
    scroll_y: f64,
}

impl Cursor {
    pub(crate) fn read(input: &TextareaState) -> Self {
        Self {
            selection: input.selected_range(),
            reversed: input.is_selection_reversed(),
            scroll: input.scroll_offset(),
            scroll_y: input.scroll_y_f64(),
        }
    }

    pub(crate) fn restore(self, input: &mut TextareaState, cx: &mut Context<TextareaState>) {
        input.set_selected_range_with_direction(self.selection, self.reversed, cx);
        input.set_scroll_offset(self.scroll, cx);
        input.set_scroll_y_f64(self.scroll_y, cx);
    }
}

#[derive(Debug)]
pub(crate) struct Recent<T> {
    entries: VecDeque<(ThreadId, T)>,
}

impl<T> Default for Recent<T> {
    fn default() -> Self {
        Self {
            entries: VecDeque::new(),
        }
    }
}

impl<T> Recent<T> {
    pub(crate) fn take(&mut self, id: &ThreadId) -> Option<T> {
        let index = self.entries.iter().position(|(owner, _)| owner == id)?;
        self.entries.remove(index).map(|(_, editor)| editor)
    }

    pub(crate) fn retain(&mut self, id: ThreadId, editor: T) -> Option<(ThreadId, T)> {
        self.take(&id);
        self.entries.push_back((id, editor));
        // The selected editor owns one additional retained history.
        if self.entries.len() >= RETAINED_UNDO_HISTORIES {
            return self.entries.pop_front();
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_oldest_undo_history_and_preserves_recent_owners() {
        let mut cache = Recent::default();
        let ids: Vec<_> = (0..RETAINED_UNDO_HISTORIES)
            .map(|n| ThreadId::new(n.to_string()))
            .collect();
        for (n, id) in ids.iter().enumerate() {
            assert_eq!(
                cache.retain(id.clone(), n),
                (n == RETAINED_UNDO_HISTORIES - 1).then(|| (ids[0].clone(), 0))
            );
        }
        assert_eq!(cache.take(&ids[0]), None);
        assert_eq!(cache.take(&ids[1]), Some(1));
        assert_eq!(cache.retain(ids[1].clone(), 1), None);
        assert_eq!(cache.retain(ids[0].clone(), 0), Some((ids[2].clone(), 2)));
        assert_eq!(cache.take(&ids[1]), Some(1));
    }
}
