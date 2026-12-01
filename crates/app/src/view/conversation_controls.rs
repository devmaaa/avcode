//! Routes composition and reading controls to the active thread.

use std::time::Duration;

use avcode_events::ThreadId;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::*;

use super::WorkspaceView;
use crate::composer::{drafts::DraftFile, editors::Recent};
use crate::thread::Item;

mod keyboard;

pub(super) struct ConversationControls {
    pub(super) search: Entity<InputState>,
    pub(super) permission_focus: FocusHandle,
    pub(super) drafts: DraftFile,
    pub(super) editor_owner: Option<ThreadId>,
    pub(super) editors: Recent<Entity<TextareaState>>,
    pub(super) disconnected: bool,
    _search_events: Subscription,
    _clock: Task<()>,
}

impl ConversationControls {
    pub(super) fn new(window: &mut Window, cx: &mut Context<WorkspaceView>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find in thread"));
        let search_events = cx.subscribe_in(&search, window, |view, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                view.read_search(cx);
            }
        });
        let clock = cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if view
                    .update(cx, |view, cx| {
                        if view.check_engine_connection()
                            || view.active_index().is_some_and(|index| {
                                view.tabs[index].running() || view.waiting_on_delegations(index)
                            })
                        {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            search,
            permission_focus: cx.focus_handle(),
            drafts: DraftFile::default(),
            editor_owner: None,
            editors: Recent::default(),
            disconnected: false,
            _search_events: search_events,
            _clock: clock,
        }
    }
}

impl WorkspaceView {
    pub(crate) fn copy_answer(&self, thread: &ThreadId, index: usize, cx: &mut App) -> bool {
        let Some(tab) = self.tab_index(thread).map(|index| &self.tabs[index]) else {
            return false;
        };
        let copy = tab.copy.borrow();
        let Some(text) = copy.answers.text(index, copy.items()) else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text.into_owned()));
        true
    }

    pub(crate) fn use_drafts(&mut self, drafts: DraftFile, cx: &App) {
        drafts.flush_on_quit(cx);
        self.conversation.drafts = drafts;
    }

    pub(super) fn changed_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.active_index() else {
            return;
        };
        let tab = &mut self.tabs[index];
        if self.input.read(cx).text().len() > crate::composer::drafts::MAX_DRAFT_BYTES {
            tab.draft_limit_notice = true;
            let previous = tab.draft.clone();
            self.input
                .update(cx, |input, cx| input.set_value(previous, window, cx));
            cx.notify();
            return;
        }
        let value = self.input.read(cx).value();
        if value != tab.draft {
            tab.draft_limit_notice = false;
            tab.draft = value;
            self.save_draft(index);
            cx.notify();
        }
    }

    pub(super) fn save_draft(&mut self, index: usize) {
        let tab = &self.tabs[index];
        self.conversation
            .drafts
            .set(&tab.info.id, tab.draft.clone());
    }

    pub(crate) fn retry_after_save_failure(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.active_index()
            && self.tabs[index].clear_save_failure()
        {
            self.focus_input(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn toggle_activity(&mut self, id: &ThreadId, item: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.tab_index(id).map(|index| &self.tabs[index]) else {
            return;
        };
        let mut expanded = tab.conversation.expanded_activity.borrow_mut();
        if !expanded.remove(&item) {
            expanded.insert(item);
        }
        if let Some(row) = tab.copy.borrow().timeline.row(item) {
            tab.list.remeasure_items(row..row + 1);
        }
        cx.notify();
    }

    pub(crate) fn reveal_conversation_item(
        &mut self,
        id: &ThreadId,
        item: usize,
        expand: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_index(id).map(|index| &self.tabs[index]) else {
            return;
        };
        let copy = tab.copy.borrow();
        let Some(row) = copy.timeline.row(item) else {
            return;
        };
        let top = copy.timeline.rows()[row];
        if copy.timeline.group(top).is_some() {
            tab.conversation.expanded_activity.borrow_mut().remove(&top);
            tab.conversation.focused_item.set(Some(item));
        }
        if expand {
            tab.expanded.borrow_mut().insert(item);
        }
        tab.list.remeasure_items(row..row + 1);
        tab.list.scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: px(0.),
        });
        cx.notify();
    }

    pub(crate) fn latest_reply(&mut self, cx: &mut Context<Self>) {
        if let Some(index) = self.active_index() {
            let tab = &self.tabs[index];
            tab.list.set_follow_mode(FollowMode::Tail);
            tab.conversation.new_reply.set(false);
            cx.notify();
        }
    }

    pub(crate) fn edit_turn_prompt(
        &mut self,
        id: &ThreadId,
        item: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self
            .active_index()
            .map(|index| &self.tabs[index])
            .filter(|tab| &tab.info.id == id)
        else {
            return;
        };
        let copy = tab.copy.borrow();
        let prompts = copy.timeline.prompts();
        let Some(index) = prompts
            .partition_point(|&prompt| prompt < item)
            .checked_sub(1)
        else {
            return;
        };
        let Item::User { text } = &copy.items()[prompts[index]] else {
            return;
        };
        let current = self.input.read(cx).value();
        let text = crate::composer::recall::restore(text, &current);
        if current.as_ref() == text {
            self.focus_input(window, cx);
            return;
        }
        self.input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.focus(window, cx);
        });
        drop(copy);
        self.changed_draft(window, cx);
    }

    fn conversation_shortcut(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match (key.key.as_str(), key.modifiers.shift) {
            (".", false) => {
                return !self.composing(window, cx) && self.stop_active_turn(window, cx);
            }
            ("f", false) => self.open_search(window, cx),
            ("g", back) if self.search_is_open() => self.step_search(back, cx),
            ("end", false) => self.latest_reply(cx),
            ("a", true) if self.waiting_permissions() > 0 => self.focus_permission(window, cx),
            _ => return false,
        }
        true
    }

    pub(super) fn allow_typing_redirect(&self, window: &Window, cx: &App) -> bool {
        !self
            .conversation
            .permission_focus
            .contains_focused(window, cx)
            && !self
                .active_index()
                .is_some_and(|index| self.tabs[index].native.is_some())
            && !self
                .conversation
                .search
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
    }

    fn recall_prompt(
        &mut self,
        index: usize,
        back: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let input = self.input.read(cx);
        if !input.focus_handle(cx).is_focused(window) || !input.selected_range().is_empty() {
            return false;
        }
        let text = input.value();
        let tab = &mut self.tabs[index];
        if !tab.recall.at_edge(&text, input.cursor(), back) {
            return false;
        }
        let copy = tab.copy.borrow();
        let Some(text) = tab
            .recall
            .step(copy.items(), copy.timeline.prompts(), &text, back)
        else {
            return false;
        };
        drop(copy);
        self.input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        self.changed_draft(window, cx);
        true
    }

    fn waiting_permissions(&self) -> usize {
        self.active_index().map_or(0, |index| {
            let tab = &self.tabs[index];
            if tab.running() {
                tab.copy.borrow().pending_decision_count()
            } else {
                0
            }
        })
    }

    pub(super) fn focus_permission(&self, window: &mut Window, cx: &mut App) {
        self.conversation.permission_focus.focus(window, cx);
    }

    pub(crate) fn step_permission(&mut self, back: bool, cx: &mut Context<Self>) {
        let Some(index) = self.active_index() else {
            return;
        };
        let tab = &mut self.tabs[index];
        let mut queue = tab.copy.borrow().pending_decisions();
        if back {
            queue.reverse();
        }
        let Some(selected) = tab.conversation.decision_shown.as_ref() else {
            return;
        };
        let Some(current) = queue.iter().position(|id| id == selected) else {
            return;
        };
        tab.conversation.decision_shown = queue.get(current + 1).or(queue.first()).cloned();
        self.load_decision_history(index);
        cx.notify();
    }

    fn search_is_open(&self) -> bool {
        self.active_index()
            .is_some_and(|index| self.tabs[index].conversation.search.open)
    }

    fn search_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match key.key.as_str() {
            "enter" => self.step_search(key.modifiers.shift, cx),
            "escape" => self.close_search(window, cx),
            _ => return false,
        }
        true
    }

    pub(crate) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.active_index() else {
            return;
        };
        let tab = &mut self.tabs[index];
        tab.conversation.search.open = true;
        let query = tab.conversation.search.query().to_owned();
        self.conversation.search.update(cx, |input, cx| {
            input.set_value(query, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.active_index() {
            self.tabs[index].conversation.search.open = false;
            self.focus_input(window, cx);
            cx.notify();
        }
    }

    pub(super) fn load_search(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.tabs[index].conversation.search.query().to_owned();
        self.conversation
            .search
            .update(cx, |input, cx| input.set_value(query, window, cx));
    }

    fn read_search(&mut self, cx: &mut Context<Self>) {
        let Some(index) = self.active_index() else {
            return;
        };
        let tab = &mut self.tabs[index];
        let search = &mut tab.conversation.search;
        let query = self.conversation.search.read(cx).value().to_string();
        if search.open && search.set_query(query, tab.copy.borrow().items()) {
            self.reveal_search(cx);
        }
    }

    pub(crate) fn step_search(&mut self, back: bool, cx: &mut Context<Self>) {
        if let Some(index) = self.active_index() {
            self.tabs[index].flush_streamed_search();
            self.tabs[index].conversation.search.step(back);
            self.reveal_search(cx);
        }
    }

    fn reveal_search(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_index().map(|index| &self.tabs[index])
            && let Some(item) = tab.conversation.search.current_item()
        {
            let id = tab.info.id.clone();
            self.reveal_conversation_item(&id, item, true, cx);
        }
        cx.notify();
    }
}
