//! Routes thread receipts and replay pages without touching another thread’s editor.

use avcode_events::{EngineEvent, RejectionKind, RequestId, ThreadEvent, ThreadId, ThreadLogEntry};
use gpui_kit::*;

use super::WorkspaceView;
use crate::rejection::{self, Scope};
use crate::thread_tab::{PageKind, Replay};

impl WorkspaceView {
    pub(super) fn apply_conversation_event(
        &mut self,
        event: EngineEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match event {
            EngineEvent::Thread { thread, entry } => {
                self.live_entries(&thread, &[entry], window, cx)
            }
            EngineEvent::ThreadReplay { thread, entries } => {
                self.live_entries(&thread, &entries, window, cx)
            }
            EngineEvent::ThreadReplayPage {
                thread,
                request,
                page,
            } => {
                if let Some(index) = self.attention_review_index(Some(&thread), request) {
                    self.receive_attention_review(index, page);
                    return true;
                }
                if self.receive_question_preview(&thread, request, &page) {
                    return true;
                }
                let rebound = self.finish_rebind(&thread, &page.entries);
                let Some(index) = self.tab_index(&thread) else {
                    return rebound;
                };
                let mut commands = Vec::new();
                if !self.tabs[index].receive_page(request, page, |command| commands.push(command)) {
                    return rebound;
                }
                self.permission_history_applied(&thread);
                if self.summary(&thread).is_some_and(|summary| {
                    summary.activity == avcode_events::ThreadActivity::Failed
                }) {
                    self.tabs[index].end_unsaved_turn();
                }
                self.thread_entries_applied(index, &thread, commands);
                self.restore_reading_position(index);
                self.focus_delegated_permission(&thread, window, cx);
                rebound || self.active_index() == Some(index)
            }
            EngineEvent::ThreadStreamLagged => {
                for tab in &mut self.tabs {
                    tab.history.lagged();
                }
                if let Some(index) = self.visible_thread_index() {
                    self.recover_thread(index);
                }
                true
            }
            EngineEvent::PromptAccepted {
                thread, request, ..
            } => self.prompt_accepted(&thread, request, window, cx),
            EngineEvent::TurnStopAccepted { thread, request } => {
                self.stop_accepted(thread.as_ref(), request)
            }
            event => self.acknowledge_delegation(&event),
        }
    }

    fn live_entries(
        &mut self,
        thread: &ThreadId,
        entries: &[ThreadLogEntry],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.question_entries_applied(thread, entries);
        let rebound = self.finish_rebind(thread, entries);
        let Some(index) = self.tab_index(thread) else {
            return rebound;
        };
        let tab = &mut self.tabs[index];
        let offscreen_reply = self.active.as_ref() == Some(thread)
            && entries
                .iter()
                .all(|entry| matches!(entry.event, ThreadEvent::MessageChunk { .. }))
            && tab.can_defer_offscreen_reply();
        let mut commands = Vec::new();
        let mut changed = false;
        for entry in entries {
            changed |= tab.apply_live(entry, |command| commands.push(command));
        }
        let attention_changed = self.refresh_permission_input(index, entries);
        self.thread_entries_applied(index, thread, commands);
        self.focus_delegated_permission(thread, window, cx);
        rebound
            || attention_changed
            || (changed && self.visible_thread_index() == Some(index) && !offscreen_reply)
    }

    fn thread_entries_applied(
        &mut self,
        index: usize,
        thread: &ThreadId,
        commands: Vec<avcode_events::Command>,
    ) {
        self.permissions_in_copy(index);
        self.questions_in_copy(index);
        if let Some(mode) = self.tabs[index].copy.borrow().waiting_mode() {
            self.shell.waiting_modes.insert(thread.clone(), mode);
        } else {
            self.shell.waiting_modes.remove(thread);
        }
        self.recover_thread(index);
        self.load_decision_history(index);
        for command in commands {
            self.send_command(command);
        }
    }

    pub(super) fn visible_thread_index(&self) -> Option<usize> {
        if self.shell.page == super::shell::Page::Attention || self.new_thread.draft.is_some() {
            return None;
        }
        self.active_index()
    }

    pub(super) fn recover_thread(&mut self, index: usize) {
        if self.visible_thread_index() != Some(index) {
            return;
        }
        let tab = &self.tabs[index];
        if tab.replay == Replay::Ready && tab.history.recover(tab.copy.borrow().last_seq()) {
            self.request_history(index, PageKind::CatchUp);
        }
    }

    pub(super) fn request_history(&mut self, index: usize, kind: PageKind) {
        if self.conversation.disconnected || self.tabs[index].history.waiting() {
            return;
        }
        let request = self.request_id();
        if let Some(command) = self.tabs[index].prepare_page(request, kind) {
            self.send_command(command);
        }
    }

    pub(crate) fn load_older_near_top(&mut self, id: &ThreadId, cx: &mut Context<Self>) {
        let Some(index) = self
            .active_index()
            .filter(|&index| &self.tabs[index].info.id == id)
        else {
            return;
        };
        let tab = &self.tabs[index];
        if tab.native.is_none() && tab.history.has_older() && tab.history.retry().is_none() {
            self.request_history(index, PageKind::Older);
            cx.notify();
        }
    }

    pub(super) fn retry_history(&mut self, cx: &mut Context<Self>) {
        if let Some(index) = self.active_index()
            && let Some(kind) = self.tabs[index].history.retry()
        {
            self.request_history(index, kind);
            cx.notify();
        }
    }

    fn prompt_accepted(
        &mut self,
        thread: &ThreadId,
        request: RequestId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(index) = self.tab_index(thread) else {
            if let Some((sent, keep)) = self
                .loaded_threads
                .submissions
                .get_mut(thread)
                .and_then(|pending| pending.accept(request))
            {
                self.loaded_threads.submissions.remove(thread);
                if !keep && self.conversation.drafts.get(thread) == sent {
                    self.conversation.drafts.set(thread, "");
                }
            }
            return false;
        };
        let Some((sent, keep)) = self.tabs[index].submission.accept(request) else {
            return false;
        };
        if !keep && self.draft_value(index, cx).as_ref() == sent {
            self.set_thread_draft(index, SharedString::default(), window, cx);
        }
        true
    }

    pub(super) fn reject_submission(
        &mut self,
        index: usize,
        request: RequestId,
        kind: RejectionKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(sent) = self.tabs[index].submission.reject(request) else {
            return false;
        };
        if !self.tabs[index].running() {
            self.tabs[index].stop.end();
        }
        self.tabs[index].notice = Some(if kind == RejectionKind::HarnessUpdateNeeded {
            self.discovery
                .update_needed(&self.tabs[index].info.driver)
                .into()
        } else {
            rejection::notice(kind, Scope::Thread)
                .unwrap_or("Couldn’t send the message. Try again.")
                .into()
        });
        if self.draft_value(index, cx).is_empty() {
            self.set_thread_draft(index, sent.into(), window, cx);
        }
        true
    }

    fn draft_value(&self, index: usize, cx: &App) -> SharedString {
        if self.active_index() == Some(index) {
            self.input.read(cx).value()
        } else {
            self.tabs[index].draft.clone()
        }
    }

    fn set_thread_draft(
        &mut self,
        index: usize,
        text: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tabs[index].draft = text.clone();
        self.tabs[index].draft_cursor = None;
        if self.active_index() == Some(index) {
            self.input
                .update(cx, |input, cx| input.set_value(text, window, cx));
        }
        self.save_draft(index);
    }

    fn stop_accepted(&mut self, thread: Option<&ThreadId>, request: RequestId) -> bool {
        if let Some(id) = thread {
            return self
                .tab_index(id)
                .is_some_and(|index| self.tabs[index].stop.accept(request));
        }
        self.new_thread
            .opening_stop()
            .is_some_and(|stop| stop.accept(request))
            || self.tabs.iter_mut().any(|tab| tab.stop.accept(request))
    }
}
