//! Routes keyboard events between the sidebar and the thread.

use gpui_kit::*;

use super::WorkspaceView;
use super::thread_setup::Menu;

impl WorkspaceView {
    pub(super) fn route_keystroke(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(menu) = self.menu {
            if key.key == "tab" && !key.modifiers.platform && !key.modifiers.control {
                cx.stop_propagation();
                let backwards = key.modifiers.shift;
                let composer = (backwards && menu == Menu::ActiveMode)
                    .then(|| self.input.read(cx).focus_handle(cx));
                advance_past_menu(backwards, composer, window, cx);
            }
            return;
        }
        if self.route_shell_key(key, window, cx) {
            cx.stop_propagation();
            return;
        }
        if self.shell_captures_text() || self.shell.focus.is_focused(window) {
            return;
        }
        if self.new_thread.draft.is_some() {
            if key.key == "escape" {
                if !self.stop_opening(cx) {
                    self.close_new_thread(window, cx);
                }
                cx.stop_propagation();
            }
            return;
        }
        if key.key == "escape" && self.cancel_delegation.is_some() {
            self.keep_delegation(window, cx);
            cx.stop_propagation();
            return;
        }
        if self.route_conversation_key(key, window, cx) {
            cx.stop_propagation();
            return;
        }
        if self.input_is_focused(window, cx)
            && !key.modifiers.platform
            && !key.modifiers.control
            && let Some(text) = &key.key_char
            && !self.allow_draft_edit(text.len(), cx)
        {
            cx.stop_propagation();
            return;
        }
        let Some(text) = key.key_char.as_ref().filter(|text| {
            text.chars()
                .any(|character| !character.is_control() && !character.is_whitespace())
        }) else {
            return;
        };
        let can_type = self.active_index().is_some_and(|index| {
            self.tabs[index].ready() && self.can_use(&self.tabs[index].info.driver)
        });
        if !can_type
            || !self.allow_typing_redirect(window, cx)
            || key.modifiers.platform
            || key.modifiers.control
            || self.input.read(cx).focus_handle(cx).is_focused(window)
        {
            return;
        }
        if !self.allow_draft_edit(text.len(), cx) {
            cx.stop_propagation();
            return;
        }
        base::TextSelection::clear(window, cx);
        self.input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.replace(text.clone(), window, cx);
        });
        cx.stop_propagation();
    }
}

fn advance_past_menu(
    backwards: bool,
    previous: Option<FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) {
    // A click can open the menu from a different tab stop than its trigger.
    window.defer(cx, move |window, cx| {
        window.dispatch_action(Box::new(base::actions::Cancel), cx);
        window.on_next_frame(move |window, cx| {
            if let Some(focus) = previous {
                focus.focus(window, cx);
            } else if backwards {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
        });
    });
}
