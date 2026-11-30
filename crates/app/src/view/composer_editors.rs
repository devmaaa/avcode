//! Switch the visible textarea without replacing an open draft's editing state.

use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::*;

use crate::composer::editors::Cursor;

use super::WorkspaceView;

impl WorkspaceView {
    pub(super) fn new_editor(window: &mut Window, cx: &mut App) -> Entity<TextareaState> {
        cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Send a message")
                .auto_grow(2, 6)
                .submit_on_enter(true)
        })
    }

    pub(super) fn watch_editor(
        input: &Entity<TextareaState>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(input, window, |this, source, event, window, cx| {
            if source != &this.input || this.active.is_none() {
                return;
            }
            match event {
                InputEvent::Change => this.changed_draft(window, cx),
                InputEvent::PressEnter {
                    secondary: false,
                    shift: false,
                } => {
                    this.send_prompt(window, cx);
                }
                _ => {}
            }
        })
    }

    pub(super) fn guard_draft_paste(
        &mut self,
        _: &base::input::Paste,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.input_is_focused(window, cx) {
            return;
        }
        if let Some(text) = cx
            .read_from_clipboard()
            .and_then(|clipboard| clipboard.text())
            && !self.allow_draft_edit(text.len(), cx)
        {
            cx.stop_propagation();
        }
    }

    pub(super) fn allow_draft_edit(&mut self, inserted: usize, cx: &mut Context<Self>) -> bool {
        let input = self.input.read(cx);
        if crate::composer::drafts::accepts_edit(
            input.text().len(),
            input.selected_range().len(),
            inserted,
        ) {
            return true;
        }
        if let Some(index) = self.active_index() {
            let draft = input.value();
            let tab = &mut self.tabs[index];
            tab.draft_limit_notice = true;
            if draft.len() <= crate::composer::drafts::MAX_DRAFT_BYTES && draft != tab.draft {
                tab.draft = draft;
                self.save_draft(index);
            }
            cx.notify();
        }
        false
    }

    pub(super) fn select_editor(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.tabs[index].info.id.clone();
        if self.conversation.editor_owner.as_ref() != Some(&id) {
            let next = self.conversation.editors.take(&id);
            self.park_editor(cx);
            self.input = next.unwrap_or_else(|| Self::new_editor(window, cx));
            self._input_subscription = Self::watch_editor(&self.input, window, cx);
            self.conversation.editor_owner = Some(id);
        }
        let tab = &mut self.tabs[index];
        let draft = tab.draft.clone();
        let cursor = std::mem::take(&mut tab.draft_cursor);
        self.input.update(cx, |input, cx| {
            if input.value() != draft {
                input.set_value(draft, window, cx);
            }
            if let Some(cursor) = cursor {
                cursor.restore(input, cx);
            }
        });
        self.focus_input(window, cx);
    }

    fn park_editor(&mut self, cx: &App) {
        let Some(id) = self.conversation.editor_owner.take() else {
            return;
        };
        let Some((evicted, editor)) = self.conversation.editors.retain(id, self.input.clone())
        else {
            return;
        };
        if let Some(index) = self.tab_index(&evicted) {
            self.tabs[index].draft_cursor = Some(Cursor::read(editor.read(cx)));
        }
    }
}
