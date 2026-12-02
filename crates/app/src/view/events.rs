//! Applies engine events and schedules one redraw per frame.

use avcode_events::{
    EngineEvent, RejectionKind, RequestId, ThreadActivity, ThreadId, ThreadInfo, ThreadSummary,
};
use gpui_kit::*;

use super::WorkspaceView;
use crate::composer::submission::stop_notice;
use crate::new_thread::Edit;
use crate::rejection::{self, Scope};
use crate::thread_tab::ThreadTab;

impl WorkspaceView {
    pub(crate) fn apply_batch(
        &mut self,
        batch: Vec<EngineEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(feature = "snapshots")]
        crate::snapshots::measure::work::events(batch.len());
        let was_connected = !self.conversation.disconnected;
        let mut changed = false;
        let mut rebuild = false;
        let mut patched = false;
        let mut check_folders = false;
        let mut turn_ended = false;
        let mut restore = false;
        let mut deleted_cursor = None;
        let mut lost_focus = false;
        for mut event in batch {
            changed |= self.receive_command_event(&mut event);
            changed |= match event {
                EngineEvent::ThreadStarted { request, thread } => {
                    self.thread_started(request, thread, window, cx);
                    true
                }
                EngineEvent::ThreadList { request, threads }
                    if Some(request) == self.pending_list =>
                {
                    let (position, removed_active) = self.remove_unlisted_threads(&threads);
                    deleted_cursor = deleted_cursor.or(position);
                    lost_focus |= removed_active;
                    restore |= self.replace_thread_list(threads, window, cx);
                    self.deletion_list_arrived(request);
                    rebuild = true;
                    check_folders = true;
                    true
                }
                EngineEvent::ThreadSummaryChanged { summary }
                    if !self.shell.deleted.contains(&summary.info.id) =>
                {
                    turn_ended |= self.ends_turn(&summary);
                    let resumed = self.observe_thread_summary(&summary, window, cx);
                    check_folders |= self
                        .summary(&summary.info.id)
                        .and_then(|row| row.working_directory.as_ref())
                        != summary.working_directory.as_ref();
                    let applied = self.shell.apply_summary(summary);
                    rebuild |= applied == super::shell::Applied::Changed;
                    patched |= applied == super::shell::Applied::Patched;
                    applied != super::shell::Applied::Same || resumed
                }
                EngineEvent::ThreadDeleted { thread } => {
                    check_folders |= self
                        .summary(&thread)
                        .is_some_and(|row| row.working_directory.is_some());
                    deleted_cursor =
                        deleted_cursor.or_else(|| self.deleted_cursor_position(&thread));
                    lost_focus |= self.forget_deleted_thread(&thread);
                    rebuild = true;
                    true
                }
                EngineEvent::DiscoveryFinished { result } => {
                    self.discovery_finished(result, window, cx);
                    true
                }
                event @ (EngineEvent::HarnessCatalogues { .. }
                | EngineEvent::HarnessCatalogueChanged { .. }) => self.apply_catalogues(event),
                EngineEvent::ThreadSaveFailed { thread, reason } => {
                    let updated = self.thread_save_failed(&thread, reason);
                    rebuild |= updated;
                    updated
                }
                EngineEvent::CommandRejected {
                    thread,
                    request,
                    reason,
                    kind,
                } => {
                    if kind == RejectionKind::Other {
                        log::warn!("command rejected: {reason}");
                    }
                    self.command_rejected(thread.as_ref(), request, kind, window, cx)
                }
                event => self.apply_conversation_event(event, window, cx),
            };
        }
        if let Some(position) = deleted_cursor {
            self.recover_deleted_cursor(position);
        }
        self.refresh_sidebar(rebuild, patched, cx);
        if check_folders || turn_ended {
            self.check_working_folders(turn_ended, cx);
        }
        if deleted_cursor.is_some() || lost_focus {
            self.recover_sidebar_focus(deleted_cursor.is_some(), lost_focus, window, cx);
        }
        if restore {
            self.restore_thread(window, cx);
        }
        if let Some(index) = self.visible_thread_index() {
            self.load_waiting_decisions(index);
        }
        self.mark_active_read(window);
        self.flush_commands();
        if changed || (was_connected && self.conversation.disconnected) {
            self.queue_paint(window, cx);
        }
    }

    /// The sidebar after a batch: rebuilt when its tree may have changed;
    /// what reads the summaries is refreshed after a patched row too.
    fn refresh_sidebar(&mut self, rebuild: bool, patched: bool, cx: &mut Context<Self>) {
        if rebuild {
            self.shell.rebuild();
        }
        if rebuild || patched {
            self.refresh_switcher(cx);
            self.load_attention_reviews(cx);
        }
    }

    /// The engine's catalogues: the answer to the list sent at start, then
    /// each change it announces.
    fn apply_catalogues(&mut self, event: EngineEvent) -> bool {
        match event {
            EngineEvent::HarnessCatalogues { catalogues, .. } => {
                self.catalogues.replace(catalogues);
                true
            }
            EngineEvent::HarnessCatalogueChanged { catalogue } => {
                self.catalogues.changed(catalogue)
            }
            _ => false,
        }
    }

    fn remove_unlisted_threads(&mut self, threads: &[ThreadSummary]) -> (Option<usize>, bool) {
        let listed: std::collections::HashSet<_> = threads.iter().map(|row| &row.info.id).collect();
        let missing: std::collections::HashSet<_> = self
            .shell
            .summaries
            .values()
            .map(|summary| &summary.info.id)
            .chain(self.tabs.iter().map(|tab| &tab.info.id))
            .filter(|id| !listed.contains(id))
            .cloned()
            .collect();
        let mut position = None;
        let mut lost_focus = false;
        for id in missing {
            position = position.or_else(|| self.deleted_cursor_position(&id));
            lost_focus |= self.forget_deleted_thread(&id);
        }
        (position, lost_focus)
    }

    fn forget_deleted_thread(&mut self, thread: &ThreadId) -> bool {
        self.dock.model_picks.remove(thread);
        self.forget_questions(thread);
        self.forget_rebind(thread);
        self.remove_thread(thread)
    }

    fn observe_thread_summary(
        &mut self,
        summary: &ThreadSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.waiting_decisions_changed(summary);
        self.delegation_summary_changed(summary);
        self.summary_for_actions(summary, window, cx);
        summary.activity != ThreadActivity::Failed
            && self
                .tab_index(&summary.info.id)
                .is_some_and(|index| self.tabs[index].clear_save_failure())
    }

    fn replace_thread_list(
        &mut self,
        threads: Vec<ThreadSummary>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let first = !self.shell.loaded;
        self.pending_list = None;
        self.list_failed = false;
        self.shell.loaded = true;
        for summary in &threads {
            self.observe_thread_summary(summary, window, cx);
            if summary.activity == ThreadActivity::Failed
                && let Some(index) = self.tab_index(&summary.info.id)
            {
                self.tabs[index].end_unsaved_turn();
            }
        }
        self.shell.summaries.clear();
        self.shell.families.clear();
        self.shell.working.clear();
        for summary in threads {
            self.shell.apply_summary(summary);
        }
        self.refresh_first_drafts(false, window, cx);
        first
    }

    fn queue_paint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.paint_queued {
            self.paint_queued = true;
            let view = cx.weak_entity();
            window.on_next_frame(move |_, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.paint_queued = false;
                    cx.notify();
                });
            });
        }
    }

    fn thread_save_failed(&mut self, thread: &ThreadId, reason: String) -> bool {
        let open = self.tab_index(thread).is_some_and(|index| {
            self.tabs[index].save_failed(reason);
            true
        });
        let Some(mut summary) = self.summary(thread).cloned() else {
            return open;
        };
        summary.mark_save_failed();
        self.waiting_decisions_changed(&summary);
        self.shell.apply_summary(summary);
        true
    }

    fn thread_started(
        &mut self,
        request: Option<RequestId>,
        info: ThreadInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = request else { return };
        if self.tab_index(&info.id).is_some() {
            return;
        }
        let place = self.first_place();
        let Some((prompt, stop)) = self.new_thread.take_start(request) else {
            return;
        };
        let id = info.id.clone();
        let mut tab = ThreadTab::new(info, prompt.is_none());
        if let Some(prompt) = prompt {
            tab.opening = true;
            if stop.active() {
                tab.draft = prompt.clone().into();
                self.conversation.drafts.set(&id, tab.draft.clone());
            }
            tab.submission.start(prompt, Some(request));
            if stop.active() {
                tab.submission.keep_draft();
            }
            tab.stop = stop;
        }
        let command = tab.prepare_seed();
        let index = self.insert_tab(tab);
        self.remember_new_thread(cx);
        if let Some(place) = place.filter(|_| self.tabs[index].opening) {
            self.conversation.drafts.finish_start(&place, &id);
            self.watch_draft_save(cx);
        }
        self.leave_new_thread();
        self.draft_input
            .entity
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.select_thread(&id, window, cx);
        if let Some(command) = command {
            self.send_command(command);
        }
    }

    fn reject_conversation(
        &mut self,
        thread: Option<&ThreadId>,
        request: RequestId,
        kind: RejectionKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(thread) = thread else {
            if self
                .new_thread
                .opening_stop()
                .is_some_and(|stop| stop.reject(request, kind))
            {
                if let Some(notice) = stop_notice(kind) {
                    self.new_thread
                        .apply(Edit::StartStopRejected(notice.into()));
                }
                return true;
            }
            return self
                .tabs
                .iter_mut()
                .any(|tab| tab.reject_stop(request, kind));
        };
        let Some(index) = self.tab_index(thread) else {
            if let Some(sent) = self
                .loaded_threads
                .submissions
                .get_mut(thread)
                .and_then(|pending| pending.reject(request))
            {
                self.loaded_threads.submissions.remove(thread);
                if self.conversation.drafts.get(thread).is_empty() {
                    self.conversation.drafts.set(thread, sent);
                }
                return true;
            }
            return false;
        };
        if self.tabs[index].reject_page(request) || self.tabs[index].reject_stop(request, kind) {
            return true;
        }
        if !self.reject_submission(index, request, kind, window, cx) {
            return false;
        }
        if kind == RejectionKind::WorkingFolderUnusable {
            self.folder_rejected(thread);
        }
        true
    }

    fn command_rejected(
        &mut self,
        thread: Option<&ThreadId>,
        request: Option<RequestId>,
        kind: RejectionKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(request) = request else {
            let changed = thread
                .and_then(|id| self.tab_index(id))
                .is_some_and(|index| self.tabs[index].command_rejected(kind));
            return changed;
        };
        if self.deletion_refused(request) {
            // A deletion refused: a list asked for now decides whether the
            // thread stays.
            return true;
        }
        if let Some(thread) = thread
            && self.finish_model_pick(thread, request)
        {
            if let Some(index) = self.tab_index(thread) {
                self.tabs[index].notice =
                    Some("Couldn’t save the model choice. Choose it again to retry.".into());
            }
            return true;
        }
        if let Some(owner) = self.decision_read_owner(request)
            && thread.is_none_or(|thread| thread == &owner)
            && self.finish_decision_read(&owner, request)
        {
            self.reject_permission_read(&owner, request);
            self.reject_question_preview(Some(&owner), request);
            self.continue_decision_reads(cx);
            return true;
        }
        if thread.is_some_and(|thread| self.finish_tool_content(thread, request, None, None))
            || self.finish_delegation_command(thread, request, Some(kind))
        {
            return true;
        }
        if self.reject_rebind(thread, request, kind)
            || self.question_rejected(thread, request, kind)
            || self.permission_rejected(thread, request, kind)
            || self.reject_question_preview(thread, request)
            || self.reject_copy_page(request, cx)
        {
            return true;
        }
        if self.reject_conversation(thread, request, kind, window, cx) {
            return true;
        }
        if Some(request) == self.new_thread.pending() {
            if let Some(place) = self.first_place() {
                self.conversation.drafts.reject_start(&place);
                self.watch_draft_save(cx);
            }
            let scope = if self
                .new_thread
                .draft
                .as_ref()
                .is_some_and(|draft| draft.parent.is_some())
            {
                Scope::StartChild
            } else {
                Scope::Start
            };
            let notice =
                rejection::notice(kind, scope).unwrap_or("Couldn’t start the thread. Try again.");
            let notice = self
                .new_thread
                .draft
                .as_ref()
                .and_then(|draft| draft.driver.as_ref())
                .filter(|_| kind == RejectionKind::HarnessUpdateNeeded)
                .map_or_else(
                    || notice.into(),
                    |driver| self.discovery.update_needed(driver),
                );
            self.new_thread.apply(Edit::Rejected(notice));
            if matches!(
                kind,
                RejectionKind::HarnessNotReady | RejectionKind::HarnessUpdateNeeded
            ) {
                self.refresh_discovery_automatically(cx);
            }
            self.focus_draft(window, cx);
            return true;
        } else if Some(request) == self.pending_list {
            self.list_failed = true;
            self.pending_list = None;
            return true;
        }
        self.reject_shell_command(request, kind, window, cx)
    }
}
