//! The Constructor Dock under the conversation, decided as data: which shelf
//! is open, what the harness shelf lists and sends, how the composer's bar
//! folds on a narrow dock, and where the keyboard goes when a request
//! arrives. The Decision Deck above the composer is decided in
//! `composer::deck`.

pub(crate) mod bar;
pub(crate) mod choice;
pub(crate) mod harness_tab;
pub(crate) mod meter;
pub(crate) mod models;
pub(crate) mod shelf;

/// Whether the editor keeps the keyboard when a request becomes the deck's
/// front card: only while the person is typing a draft at that moment, so
/// the editor never loses their keys; otherwise the card takes the focus.
pub(crate) fn editor_keeps_focus(editor_focused: bool, draft: bool) -> bool {
    editor_focused && draft
}

#[cfg(test)]
mod tests {
    use super::editor_keeps_focus;

    #[test]
    fn typing_keeps_the_editor() {
        assert!(editor_keeps_focus(true, true));
        assert!(!editor_keeps_focus(true, false));
        assert!(!editor_keeps_focus(false, true));
    }
}
