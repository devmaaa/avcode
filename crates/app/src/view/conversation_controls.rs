//! Routes composition and reading controls to the active thread.

use avcode_events::ThreadId;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::*;

use super::WorkspaceView;
use crate::composer::{drafts::DraftFile, editors::Recent};

mod keyboard;

pub(super) struct ConversationControls {
    pub(super) search: Entity<InputState>,
    pub(super) permission_focus: FocusHandle,
    pub(super) drafts: DraftFile,
    pub(super) draft_check: Option<Task<()>>,
    /// Background draft saves and who waits for them.
    pub(super) draft_saves: super::draft_saves::Saves<super::draft_saves::Then>,
    /// Ends a New Thread send whose start is not saved in time.
    pub(super) first_send_bound: Option<Task<()>>,
    pub(super) recovery_key: Option<String>,
    pub(super) editor_owner: Option<ThreadId>,
    pub(super) editors: Recent<Entity<TextareaState>>,
    pub(super) disconnected: bool,
    /// A whole-thread copy waiting for older pages.
    pub(super) copy_load: Option<super::thread_copy::CopyLoad>,
    _search_events: Subscription,
}

impl ConversationControls {
    pub(super) fn new(window: &mut Window, cx: &mut Context<WorkspaceView>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find in thread"));
        let search_events = cx.subscribe_in(&search, window, |view, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                view.read_search(cx);
            }
        });
        Self {
            search,
            permission_focus: cx.focus_handle(),
            drafts: DraftFile::default(),
            draft_check: None,
            draft_saves: Default::default(),
            first_send_bound: None,
            recovery_key: None,
            editor_owner: None,
            editors: Recent::default(),
            disconnected: false,
            copy_load: None,
            _search_events: search_events,
        }
    }
}

impl WorkspaceView {
    /// What the active thread draws that moves with the clock, said at the
    /// start of each frame: a running turn's elapsed seconds under the
    /// composer, and the instant a usage window resets and its notice
    /// goes. Rows that move by the second say so themselves when drawn.
    pub(crate) fn clock_frame(&self) {
        self.shell.clock.frame();
        let Some(index) = self.active_index() else {
            return;
        };
        let tab = &self.tabs[index];
        if tab.running() {
            self.shows_seconds();
        }
        let now = self.seconds_now();
        if let Some(reset) = tab
            .copy
            .borrow()
            .usage_limits()
            .and_then(|limits| crate::usage_limit::next_reset(limits, now))
        {
            self.label_changes_at(reset);
        }
    }

    pub(crate) fn copy_answer(&self, thread: &ThreadId, index: usize, cx: &mut App) -> bool {
        let Some(tab) = self.tab_index(thread).map(|index| &self.tabs[index]) else {
            return false;
        };
        let shown = tab.conversation_copy();
        let copy = shown.borrow();
        let Some(text) = copy.answers.text(index, copy.items()) else {
            return false;
        };
        crate::clipboard::write(cx, ClipboardItem::new_string(text.into_owned()));
        true
    }

    pub(crate) fn use_drafts(&mut self, drafts: DraftFile) {
        self.conversation.drafts = drafts;
    }

    pub(super) fn changed_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.active_index() else {
            return;
        };
        let tab = &mut self.tabs[index];
        if self.shell.deletions.includes(&tab.info.id) {
            // Being deleted: the composer is closed and keeps the draft it
            // had, so nothing typed now could be erased by the deletion.
            let kept = tab.draft.clone();
            if self.input.read(cx).value() != kept {
                self.input
                    .update(cx, |input, cx| input.set_value(kept, window, cx));
            }
            return;
        }
        if self.input.read(cx).text().len() > crate::composer::drafts::MAX_DRAFT_BYTES {
            tab.draft_limit_notice = true;
            let previous = tab
                .recall
                .preview()
                .map_or_else(|| tab.draft.clone(), |text| text.to_owned().into());
            self.input
                .update(cx, |input, cx| input.set_value(previous, window, cx));
            cx.notify();
            return;
        }
        let value = self.input.read(cx).value();
        if tab.recall.showing(&value) {
            return;
        }
        tab.recall.dismiss();
        if value != tab.draft {
            tab.draft_limit_notice = false;
            // A changed draft is not the one Return was refused for.
            tab.return_while_running = false;
            tab.draft = value;
            self.save_draft(index);
            self.watch_draft_save(cx);
            cx.notify();
        }
    }

    pub(super) fn park_draft_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.changed_draft(window, cx);
        self.dismiss_draft_preview(window, cx);
    }

    pub(super) fn dismiss_draft_preview(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(index) = self.active_index() else {
            return false;
        };
        if !self.tabs[index].recall.dismiss() {
            return false;
        }
        let draft = self.tabs[index].draft.clone();
        self.input
            .update(cx, |input, cx| input.set_value(draft, window, cx));
        cx.notify();
        true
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
        let Some(tab) = self.tab_index(id).map(|index| &mut self.tabs[index]) else {
            return;
        };
        let mut expanded = tab.conversation.expanded_activity.borrow_mut();
        let open = !expanded.remove(&item);
        if open {
            expanded.insert(item);
        }
        let shown = tab.conversation_copy();
        let shown = shown.borrow();
        if let Some(seq) = shown.item_seq(item) {
            tab.conversation.open_groups.set(seq, open);
        }
        if let Some(row) = shown.timeline.row(item) {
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
        let Some(index) = self.tab_index(id) else {
            return;
        };
        let tab = &mut self.tabs[index];
        let shown = tab.conversation_copy();
        let copy = shown.borrow();
        let Some(row) = copy.timeline.row(item) else {
            return;
        };
        let top = copy.timeline.rows()[row];
        let grouped = copy.timeline.group(top).is_some();
        if grouped {
            tab.conversation.expanded_activity.borrow_mut().remove(&top);
        }
        tab.conversation.focused_item.set(Some(item));
        if expand {
            if matches!(
                copy.items().get(item),
                Some(crate::thread::Item::Delegation(_))
            ) {
                tab.expanded.borrow_mut().remove(&item);
            } else {
                tab.expanded.borrow_mut().insert(item);
            }
        }
        let prefix = if grouped { px(88.) } else { px(48.) };
        if self.active.as_ref() == Some(id)
            && self
                .dock
                .measured
                .uncovered()
                .is_some_and(|room| room < prefix)
        {
            tab.conversation.deck_tucked = true;
        }
        tab.list.remeasure_items(row..row + 1);
        tab.list.scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: px(0.),
        });
        let find_line = tab.conversation.search.current_item() == Some(item)
            && matches!(
                copy.items().get(item),
                Some(crate::thread::Item::Message { .. } | crate::thread::Item::User { .. })
            );
        self.dock.reveal =
            (!find_line).then(|| super::layout::reveal::Request::new(id.clone(), item, row));
        cx.notify();
    }

    pub(crate) fn latest_reply(&mut self, cx: &mut Context<Self>) {
        if let Some(index) = self.active_index() {
            if self.tabs[index].history.needs_latest() {
                self.tabs[index].history.cancel_read_request();
                self.request_history(index, crate::thread_tab::PageKind::Latest);
                cx.notify();
                return;
            }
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
        let shown = tab.conversation_copy();
        let copy = shown.borrow();
        let Some(text) = copy.turn_prompt(item) else {
            return;
        };
        let current = tab.draft.clone();
        let text = crate::composer::recall::restore(text, &current);
        drop(copy);
        self.dismiss_draft_preview(window, cx);
        if current.as_ref() == text {
            self.focus_input(window, cx);
            return;
        }
        self.input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.focus(window, cx);
        });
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
            ("a", true) if self.waiting_permissions() > 0 => self.bring_decisions_front(window, cx),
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
        // The editor can still have a queued Change when Up follows a keystroke.
        self.changed_draft(window, cx);
        let input = self.input.read(cx);
        let text = input.value();
        let tab = &mut self.tabs[index];
        if !tab.recall.at_edge(&text, input.cursor(), back) {
            return false;
        }
        let copy = tab.copy.borrow();
        let Some(text) = tab
            .recall
            .step(copy.items(), copy.timeline.prompts(), &tab.draft, back)
        else {
            return false;
        };
        drop(copy);
        self.input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        cx.notify();
        true
    }

    fn waiting_permissions(&self) -> usize {
        self.active_index()
            .map_or(0, |index| self.tabs[index].decisions.order().len())
    }

    pub(super) fn focus_permission(&self, window: &mut Window, cx: &mut App) {
        self.conversation.permission_focus.focus(window, cx);
    }

    pub(crate) fn step_permission(&mut self, back: bool, cx: &mut Context<Self>) {
        let Some(index) = self.active_index() else {
            return;
        };
        let tab = &mut self.tabs[index];
        let Some(selected) = tab.conversation.decision_shown.as_ref() else {
            return;
        };
        let Some(position) = tab.decisions.position(selected) else {
            return;
        };
        let queue = tab.decisions.order();
        let next = if back {
            position.checked_sub(1).unwrap_or(queue.len() - 1)
        } else {
            (position + 1) % queue.len()
        };
        tab.conversation.decision_shown = queue.get(next).cloned();
        self.load_waiting_decisions(index);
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
        let shown = tab.conversation_copy();
        let search = &mut tab.conversation.search;
        let query = self.conversation.search.read(cx).value().to_string();
        if search.open && search.set_query(query, &shown.borrow()) {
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
