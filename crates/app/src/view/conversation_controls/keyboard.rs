//! The composer’s submit and Stop shortcuts and connection status.

use gpui_kit::*;

use super::WorkspaceView;

impl WorkspaceView {
    pub(in crate::view) fn route_conversation_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(index) = self.active_index() else {
            return false;
        };
        if self.native_key(key, window, cx) {
            return true;
        }
        if self.tabs[index].native.is_some() {
            return false;
        }
        let composer_focused = self.input_is_focused(window, cx);
        if composer_focused
            && matches!(key.key.as_str(), "enter" | "escape" | "up" | "down")
            && self.composing(window, cx)
        {
            return true;
        }
        if key.modifiers.platform && !key.modifiers.control && !key.modifiers.alt {
            return self.conversation_shortcut(key, window, cx);
        }
        if self
            .conversation
            .search
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            return self.search_key(key, window, cx);
        }
        if key.modifiers.modified() {
            return false;
        }
        match key.key.as_str() {
            "enter" if composer_focused => {
                if self.check_engine_connection() {
                    cx.notify();
                }
                self.conversation.disconnected
            }
            "escape"
                if self
                    .conversation
                    .permission_focus
                    .contains_focused(window, cx) =>
            {
                // From the deck's front card, Esc tucks the deck and gives
                // the keyboard to the composer, where the draft waits.
                if self.tabs[index].native.is_none()
                    && super::super::permissions::selected_decision(&self.tabs[index]).is_some()
                {
                    self.tuck_deck(window, cx);
                } else {
                    self.focus_input(window, cx);
                }
                true
            }
            "escape" if base::TextSelection::has_selection(window, cx) => {
                base::TextSelection::clear(window, cx);
                true
            }
            "escape" if composer_focused => self.dismiss_draft_preview(window, cx),
            "up" | "down" => self.recall_prompt(index, key.key == "up", window, cx),
            _ => false,
        }
    }

    pub(in crate::view) fn composing(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.input.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        })
    }

    pub(in crate::view) fn submit_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.check_engine_connection() {
            cx.notify();
        }
        if !self.conversation.disconnected && !self.composing(window, cx) {
            self.send_prompt(window, cx);
        }
    }

    pub(in crate::view) fn stop_active_turn(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.check_engine_connection() {
            cx.notify();
        }
        let Some(index) = self.active_index() else {
            return false;
        };
        let request = self.request_id();
        let tab = &mut self.tabs[index];
        if let Some(command) = tab.prepare_stop(request) {
            self.send_command(command);
            self.focus_input(window, cx);
            cx.notify();
            true
        } else {
            tab.stopping()
        }
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn snapshot_composer(&self) -> Entity<component::input::TextareaState> {
        self.input.clone()
    }
}
