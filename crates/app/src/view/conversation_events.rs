//! Routes thread receipts and replay pages without touching another thread’s editor.

use avcode_events::{
    EngineEvent, RejectionKind, RequestId, ThreadEvent, ThreadId, ThreadLogEntry, ThreadLogPage,
};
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
            EngineEvent::PermissionReview {
                thread,
                id,
                seq,
                scope_start,
                request,
                version,
                other_waiting,
                entries,
            } => {
                let completed = self.finish_decision_read(&thread, request);
                let applied = self.tab_index(&thread).is_some_and(|index| {
                    self.tabs[index].accept_permission_read(
                        (&id, seq, request, scope_start),
                        version,
                        other_waiting,
                        &entries,
                    )
                });
                if completed {
                    self.continue_decision_reads(cx);
                }
                applied
            }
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
                let changed = match self.finish_permission_input(&thread, answer) {
                    Ok(()) => true,
                    Err(answer) => {
                        self.finish_tool_content(&thread, request, Some(seq), answer.content)
                    }
                };
                if self.finish_decision_read(&thread, request) {
                    self.continue_decision_reads(cx);
                }
                self.enforce_loaded_history(cx);
                changed
            }
            EngineEvent::Thread { thread, entry } => {
                if let ThreadEvent::TurnEnd {
                    reason, failure, ..
                } = &entry.event
                    && crate::conversation::turn::refreshes_discovery(*reason, *failure)
                {
                    self.refresh_discovery_automatically(cx);
                }
                self.live_entries(&thread, &[entry], window, cx)
            }
            EngineEvent::ThreadReplay {
                thread, entries, ..
            } => self.live_entries(&thread, &entries, window, cx),
            EngineEvent::ThreadReplayPage {
                thread,
                request,
                page,
            } => self.apply_replay_page(thread, request, page, window, cx),
            EngineEvent::ThreadPreparation { threads } => {
                let changed = self.preparing_threads != threads;
                self.preparing_threads = threads;
                changed
            }
            EngineEvent::ThreadStreamLagged => {
                self.preparing_threads.clear();
                self.recover_event_stream(cx);
                true
            }
            EngineEvent::ModelChoiceAccepted { thread, request } => {
                self.finish_model_pick(&thread, request)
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

    fn recover_event_stream(&mut self, cx: &App) {
        for tab in &mut self.tabs {
            tab.history.lagged();
            tab.tool_review.borrow_mut().interrupted();
            tab.invalidate_permission_reads();
        }
        let shown = self.visible_thread_index();
        if let Some(index) = shown {
            self.recover_thread(index);
            self.commands.shown_first(&self.tabs[index].info.id);
        }
        self.pending_list = None;
        self.refresh_threads();
        let request = self.request_id();
        self.send_command(avcode_events::Command::ListHarnessCatalogues { request });
        for index in 0..self.tabs.len() {
            if Some(index) != shown {
                self.recover_thread(index);
            }
            self.load_waiting_decisions(index);
        }
        self.load_attention_reviews(cx);
    }

    fn apply_replay_page(
        &mut self,
        thread: ThreadId,
        request: Option<RequestId>,
        page: ThreadLogPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        #[cfg(feature = "snapshots")]
        let started = std::time::Instant::now();
        #[cfg(feature = "snapshots")]
        Self::snapshot_record_replay(&page);
        if self.awaits_copy_page(&thread, request) {
            self.receive_copy_page(page, cx);
            return false;
        }
        let question = self.receive_question_preview(&thread, request, &page);
        if request.is_some_and(|request| self.finish_decision_read(&thread, request)) {
            self.continue_decision_reads(cx);
            return question;
        }
        if question {
            return true;
        }
        let rebound = self.finish_rebind(&thread, &page.entries);
        let Some(index) = self.tab_index(&thread) else {
            return rebound;
        };
        let page = match self.tabs[index].prepare_reading_page(request, page) {
            Ok(preparation) => {
                self.reduce_reading_page(thread, preparation, window, cx);
                return rebound;
            }
            Err(page) => page,
        };
        let mut commands = Vec::new();
        if !self.tabs[index].receive_page(request, page, |command| commands.push(command)) {
            return rebound;
        }
        if self
            .summary(&thread)
            .is_some_and(|summary| summary.activity == avcode_events::ThreadActivity::Failed)
        {
            self.tabs[index].end_unsaved_turn();
        }
        self.thread_entries_applied(index, &thread, commands);
        self.restore_reading_position(index);
        self.focus_delegated_permission(&thread, window, cx);
        let visible = self.active_index() == Some(index) || self.attention_follows(&thread);
        #[cfg(feature = "snapshots")]
        self.tabs[index].history.note_main_step(started.elapsed());
        self.enforce_loaded_history(cx);
        rebound || visible
    }

    fn reduce_reading_page(
        &mut self,
        thread: ThreadId,
        preparation: crate::thread_tab::Preparation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pending = cx.background_spawn(async move { preparation.reduce() });
        cx.spawn_in(window, async move |view, cx| {
            let page = pending.await;
            let _ = cx.update(|_, cx| {
                view.update(cx, |view, cx| view.finish_reading_page(&thread, page, cx))
            });
        })
        .detach();
    }

    fn finish_reading_page(
        &mut self,
        thread: &ThreadId,
        page: crate::thread_tab::Prepared,
        cx: &mut Context<Self>,
    ) {
        #[cfg(feature = "snapshots")]
        let started = std::time::Instant::now();
        let Some(index) = self.tab_index(thread) else {
            return;
        };
        if self.tabs[index].apply_reading_page(page) {
            self.recover_thread(index);
            self.restore_reading_position(index);
            #[cfg(feature = "snapshots")]
            self.tabs[index].history.note_main_step(started.elapsed());
            self.enforce_loaded_history(cx);
            cx.notify();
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
        let permission_stale = self.tabs[index].observe_permission_changes(entries);
        self.thread_entries_applied(index, thread, commands);
        if permission_stale && self.attention_follows(thread) {
            self.load_attention_reviews(cx);
        }
        self.focus_delegated_permission(thread, window, cx);
        let visible = rebound
            || self.attention_follows(thread)
            || ((changed || permission_stale)
                && self.visible_thread_index() == Some(index)
                && !offscreen_reply);
        self.enforce_loaded_history(cx);
        visible
    }

    fn thread_entries_applied(
        &mut self,
        index: usize,
        thread: &ThreadId,
        commands: Vec<avcode_events::Command>,
    ) {
        if let Some(mode) = self.tabs[index].copy.borrow().waiting_mode() {
            self.shell.waiting_modes.insert(thread.clone(), mode);
        } else {
            self.shell.waiting_modes.remove(thread);
        }
        self.recover_thread(index);
        self.load_waiting_decisions(index);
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
        if !tab.history.recovering()
            && self.visible_thread_index() != Some(index)
            && !self.attention_follows(&tab.info.id)
        {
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

    pub(crate) fn load_newer_near_bottom(&mut self, id: &ThreadId, cx: &mut Context<Self>) {
        let Some(index) = self
            .active_index()
            .filter(|&index| &self.tabs[index].info.id == id)
        else {
            return;
        };
        let tab = &self.tabs[index];
        if tab.native.is_none() && tab.history.has_newer() && tab.history.retry().is_none() {
            self.request_history(index, PageKind::Newer);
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
        if keep && self.active_index() == Some(index) && self.tabs[index].recall.showing(&sent) {
            self.dismiss_draft_preview(window, cx);
        } else if !keep && self.tabs[index].draft.as_ref() == sent {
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
        if self.tabs[index].draft.is_empty() && self.tabs[index].recall.preview().is_none() {
            self.set_thread_draft(index, sent.into(), window, cx);
        }
        true
    }

    pub(super) fn set_thread_draft(
        &mut self,
        index: usize,
        text: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tabs[index].draft = text.clone();
        self.tabs[index].draft_cursor = None;
        if self.active_index() == Some(index) && self.tabs[index].recall.preview().is_none() {
            self.input
                .update(cx, |input, cx| input.set_value(text, window, cx));
        }
        self.save_draft(index);
        self.watch_draft_save(cx);
    }

    fn stop_accepted(&mut self, thread: Option<&ThreadId>, request: RequestId) -> bool {
        if let Some(id) = thread {
            return self
                .tab_index(id)
                .is_some_and(|index| self.tabs[index].accept_stop(request));
        }
        self.new_thread
            .opening_stop()
            .is_some_and(|stop| stop.accept(request))
            || self.tabs.iter_mut().any(|tab| tab.stop.accept(request))
    }
}
