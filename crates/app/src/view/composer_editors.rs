//! Switch the visible textarea without replacing an open draft's editing state.

use gpui_kit::EntityInputHandler as _;
use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::*;

use crate::composer::editors::Cursor;

use super::WorkspaceView;

impl WorkspaceView {
    pub(super) fn new_editor(window: &mut Window, cx: &mut App) -> Entity<TextareaState> {
        cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Send a message")
                .auto_grow(1, 6)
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

    /// Runs before an editor's own paste: keeps the draft within its limit,
    /// pastes copied files as their paths and says what cannot be pasted.
    pub(super) fn guard_draft_paste(
        &mut self,
        _: &base::input::Paste,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let thread = self.input_is_focused(window, cx);
        let first_message = self.new_thread.draft.is_some()
            && self
                .draft_input
                .entity
                .read(cx)
                .focus_handle(cx)
                .is_focused(window);
        if !thread && !first_message {
            return;
        }
        let Some(clipboard) = cx.read_from_clipboard() else {
            return;
        };
        let plan = crate::composer::paste::plan(clipboard.entries());
        if thread && !self.allow_draft_edit(plan.inserted, cx) {
            cx.stop_propagation();
            return;
        }
        if !thread && !self.allow_first_message_edit(plan.inserted, cx) {
            cx.stop_propagation();
            return;
        }
        if let Some(notice) = plan.notice {
            if thread {
                if let Some(index) = self.active_index() {
                    self.tabs[index].notice = Some(notice.into());
                }
            } else {
                // Information, not a refused start.
                self.change_draft(
                    crate::new_thread::Edit::InputNotice(Some(notice.into())),
                    cx,
                );
            }
        }
        let Some(text) = plan.replace else {
            cx.notify();
            return;
        };
        cx.stop_propagation();
        let editor = if thread {
            self.input.clone()
        } else {
            self.draft_input.entity.clone()
        };
        editor.update(cx, |input, cx| {
            input.replace_text_in_range(None, &text, window, cx);
        });
        if thread {
            self.changed_draft(window, cx);
        } else {
            let value = editor.read(cx).value();
            self.conversation.drafts.set_new_thread(value);
        }
        cx.notify();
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

    /// The New Thread editor keeps its first message within the draft
    /// limit as the thread's composer does, and says so.
    fn allow_first_message_edit(&mut self, inserted: usize, cx: &mut Context<Self>) -> bool {
        let input = self.draft_input.entity.read(cx);
        if crate::composer::drafts::accepts_edit(
            input.text().len(),
            input.selected_range().len(),
            inserted,
        ) {
            return true;
        }
        self.change_draft(
            crate::new_thread::Edit::InputNotice(Some(
                crate::composer::drafts::LIMIT_NOTICE.into(),
            )),
            cx,
        );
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
        let placeholder = crate::composer::placeholder(&tab.info.driver);
        self.input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx);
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
