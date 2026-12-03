//! Window commands and focus routing for the selected native timeline.

use avcode_events::{PermissionId, ThreadId};
use gpui_kit::*;

use crate::conversation::native::Open;

use super::WorkspaceView;

impl WorkspaceView {
    pub(crate) fn open_native(
        &mut self,
        thread: &ThreadId,
        id: &str,
        return_focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self
            .active_index()
            .filter(|&index| &self.tabs[index].info.id == thread)
        else {
            return;
        };
        let tab = &mut self.tabs[index];
        let follow = {
            let shown = tab.conversation_copy();
            let copy = shown.borrow();
            let Some(agent) = copy.native.get(id) else {
                return;
            };
            agent.state().ongoing()
        };
        let mut open = Open::new(id.to_owned(), cx.focus_handle().tab_stop(true), tab, follow);
        open.return_focus = return_focus;
        if let Some(previous) = tab.native.take() {
            open.parent_scroll = previous.parent_scroll;
            open.followed_parent = previous.followed_parent;
            open.return_focus = open.return_focus.or(previous.return_focus);
        }
        open.back.focus(window, cx);
        tab.list.pause_following_tail();
        tab.native = Some(open);
        base::TextSelection::clear(window, cx);
        cx.notify();
    }

    pub(crate) fn close_native(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.active_index() else {
            return;
        };
        let tab = &mut self.tabs[index];
        let Some(open) = tab.native.take() else {
            return;
        };
        let resume_tail = open.followed_parent && !tab.parent_list_changed();
        tab.sync_list();
        if resume_tail {
            tab.list.set_follow_mode(FollowMode::Tail);
        } else {
            tab.list.scroll_to(open.parent_scroll);
        }
        base::TextSelection::clear(window, cx);
        if let Some(focus) = open.return_focus {
            focus.focus(window, cx);
        } else {
            self.focus_input(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn step_native(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.active_index().and_then(|index| {
            let tab = &self.tabs[index];
            let open = tab.native.as_ref()?;
            let shown = tab.conversation_copy();
            let copy = shown.borrow();
            let order = copy.native.order();
            let at = order.iter().position(|id| id == &open.id)?;
            let next = (if back { at + order.len() - 1 } else { at + 1 }) % order.len();
            (next != at).then(|| (tab.info.id.clone(), order[next].clone()))
        });
        if let Some((thread, next)) = next {
            self.open_native(&thread, &next, None, window, cx);
        }
    }

    pub(crate) fn show_native_permission(
        &mut self,
        thread: &ThreadId,
        native: &str,
        id: PermissionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_native(thread, native, None, window, cx);
        if let Some(index) = self.active_index()
            && let Some(open) = &mut self.tabs[index].native
            && open.id == native
        {
            open.jump_to(id);
        }
    }

    pub(crate) fn focus_native_permission(
        &mut self,
        id: &PermissionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.active_index() else {
            return;
        };
        let tab = &mut self.tabs[index];
        let copy = tab.copy.borrow();
        if copy.pending_permission(id).is_some() {
            tab.conversation.decision_shown =
                Some(crate::thread::questions::DecisionId::Permission(id.clone()));
            self.conversation.permission_focus.focus(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn toggle_native_item(
        &mut self,
        thread: &ThreadId,
        native: &str,
        item: usize,
        activity: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self
            .tab_index(thread)
            .and_then(|index| self.tabs.get(index))
        else {
            return;
        };
        let Some(open) = tab.native.as_ref().filter(|open| open.id == native) else {
            return;
        };
        let shown = tab.conversation_copy();
        let copy = shown.borrow();
        let Some(agent) = copy.native.get(native) else {
            return;
        };
        let mut visible = if activity {
            open.activity.borrow_mut()
        } else {
            open.expanded.borrow_mut()
        };
        if !visible.remove(&item) {
            visible.insert(item);
        }
        open.remeasure(&agent.timeline, item);
        cx.notify();
    }

    pub(crate) fn copy_native_answer(
        &self,
        thread: &ThreadId,
        native: &str,
        item: usize,
        cx: &mut App,
    ) {
        let Some(tab) = self
            .tab_index(thread)
            .and_then(|index| self.tabs.get(index))
        else {
            return;
        };
        let shown = tab.conversation_copy();
        let copy = shown.borrow();
        let Some(agent) = copy.native.get(native) else {
            return;
        };
        let timeline = &agent.timeline;
        if let Some(text) = timeline.answers.text(item, timeline.items()) {
            crate::clipboard::write(cx, ClipboardItem::new_string(text.into_owned()));
        }
    }

    pub(super) fn native_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self
            .active_index()
            .is_some_and(|index| self.tabs[index].native.is_some())
        {
            return false;
        }
        match key.key.as_str() {
            "escape" if !key.modifiers.modified() => {
                if base::TextSelection::has_selection(window, cx) {
                    base::TextSelection::clear(window, cx);
                } else {
                    self.close_native(window, cx);
                }
            }
            "left" | "right"
                if key.modifiers.alt && !key.modifiers.platform && !key.modifiers.control =>
            {
                self.step_native(key.key == "left", window, cx);
            }
            "end" if key.modifiers.platform => {
                if let Some(open) = self
                    .active_index()
                    .and_then(|index| self.tabs[index].native.as_ref())
                {
                    open.list.set_follow_mode(FollowMode::Tail);
                    cx.notify();
                }
            }
            _ => return false,
        }
        true
    }
}
