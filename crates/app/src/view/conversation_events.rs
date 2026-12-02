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
            EngineEvent::ToolContent {
                thread,
                seq,
                request,
                content,
                raw_input,
            } => {
                let answer = crate::permission::full_input::Answer {
                    seq,
                    request,
                    content,
                    raw_input,
                };
                match self.finish_permission_input(&thread, answer) {
                    Ok(()) => true,
                    Err(answer) => {
                        self.finish_tool_content(&thread, request, Some(seq), answer.content)
                    }
                }
            }
            EngineEvent::Thread { thread, entry } => {
                if let ThreadEvent::TurnEnd {
                    reason, failure, ..
                } = &entry.event
                    && crate::conversation::turn::refreshes_discovery(*reason, *failure)
                {
                    // Nothing reached the harness: discovery checks it again
                    // so the next send can use what it finds.
                    self.refresh_discovery(cx);
                }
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
                if self.awaits_copy_page(&thread, request) {
                    self.receive_copy_page(page, cx);
                    return false;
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
                rebound || self.active_index() == Some(index) || self.attention_follows(&thread)
            }
            EngineEvent::ThreadStreamLagged => {
                for tab in &mut self.tabs {
                    tab.history.lagged();
                    tab.tool_review.borrow_mut().interrupted();
                    for input in tab.permission_inputs.values_mut() {
                        input.interrupted();
                    }
                }
                if let Some(index) = self.visible_thread_index() {
                    self.recover_thread(index);
                }
                self.load_attention_reviews(cx);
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

    pub(crate) fn request_tool_content(
        &mut self,
        thread: &ThreadId,
        seq: avcode_events::Seq,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.tab_index(thread) else {
            return;
        };
        let request = self.request_id();
        let previous = self.tabs[index]
            .tool_review
            .borrow_mut()
            .begin(seq, request);
        if let Some(previous) = previous {
            self.tabs[index].remeasure_tool_review(previous);
        }
        if !self.send_command(avcode_events::Command::ReadToolContent {
            thread: thread.clone(),
            seq,
            request,
        }) {
            self.finish_tool_content(thread, request, Some(seq), None);
        }
        cx.notify();
    }

    pub(super) fn finish_tool_content(
        &mut self,
        thread: &ThreadId,
        request: RequestId,
        seq: Option<avcode_events::Seq>,
        content: Option<Vec<avcode_events::ToolCallContent>>,
    ) -> bool {
        let Some(index) = self.tab_index(thread) else {
            return false;
        };
        let tab = &self.tabs[index];
        let changed = tab.tool_review.borrow_mut().complete(request, seq, content);
        if changed && let Some(seq) = seq {
            tab.remeasure_tool_review(seq);
        }
        changed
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
        let permission_stale = {
            let tab = &self.tabs[index];
            let copy = tab.copy.borrow();
            (copy.pending().next().is_some() && !tab.history.is_current(copy.last_seq()))
                || entries
                    .first()
                    .is_some_and(|entry| copy.permission_history_changed(entry.seq))
        };
        self.thread_entries_applied(index, thread, commands);
        self.focus_delegated_permission(thread, window, cx);
        rebound
            || self.attention_follows(thread)
            || ((changed || permission_stale)
                && self.visible_thread_index() == Some(index)
                && !offscreen_reply)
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
        let tab = &self.tabs[index];
        if self.visible_thread_index() != Some(index) && !self.attention_follows(&tab.info.id) {
            return;
        }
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
