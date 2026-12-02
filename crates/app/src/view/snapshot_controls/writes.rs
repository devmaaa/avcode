//! Workspace access for the checks of drafts, deletion and quit waiting
//! on a writer.

use avcode_events::ThreadId;
use gpui_kit::{Context, Window};

use super::WorkspaceView;

/// Where a quit stands: waiting for a save, and asking the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct QuitState {
    pub(crate) waiting: bool,
    pub(crate) asking: bool,
}

impl WorkspaceView {
    /// Marks a draft flush as out without sending one, so later saves
    /// queue behind it as behind a flush the disk never answers.
    pub(crate) fn snapshot_hold_draft_flush(&mut self) -> bool {
        self.conversation.draft_saves.ask(None)
    }

    /// Answers the held flush as saved.
    pub(crate) fn snapshot_release_draft_flush(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.draft_flush_finished(Ok(None), window, cx);
    }

    /// Types `text` into the active thread's composer, through its own
    /// edit handler.
    pub(crate) fn snapshot_type_draft(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.input
            .update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        self.changed_draft(window, cx);
    }

    /// Puts a draft in the store as a reopened store would, bypassing the
    /// composer.
    pub(crate) fn snapshot_restore_draft(&mut self, thread: &ThreadId, text: &str) {
        self.conversation.drafts.set(thread, text.to_owned());
    }

    /// The text kept for recovery from `thread`, if any.
    pub(crate) fn snapshot_recovered(&self, thread: &ThreadId) -> Option<String> {
        let drafts = &self.conversation.drafts;
        let mut after = None;
        while let Some(found) = drafts.next_recovery(after) {
            if matches!(found.source, crate::composer::drafts::recovery::Source::Thread(source) if source == thread.as_str())
            {
                return Some(found.text.to_owned());
            }
            after = Some(found.key);
        }
        None
    }

    /// A deletion of `thread` as if confirmed and sent with no draft to
    /// save: its request, for the receipts a check delivers by hand. The
    /// engine never hears of it.
    pub(crate) fn snapshot_seed_sent_delete(
        &mut self,
        thread: &ThreadId,
        cx: &mut Context<Self>,
    ) -> avcode_events::RequestId {
        let wait = self.request_id();
        let request = self.request_id();
        self.shell.deletions.begin(wait, [thread.clone()]);
        self.shell.deletions.sent(wait, request);
        self.bound_deletion(wait, cx);
        request
    }

    /// A draft flush is out: its answer and its waiters have not run.
    pub(crate) fn snapshot_draft_flush_out(&self) -> bool {
        self.conversation.draft_saves.out()
    }

    pub(crate) fn snapshot_deletion_unconfirmed(&self, thread: &ThreadId) -> bool {
        self.shell.deletions.unconfirmed(thread)
    }

    /// A setting change made as the person would, through its own path.
    pub(crate) fn snapshot_change_setting(
        &mut self,
        change: crate::preferences::Change,
        cx: &mut Context<Self>,
    ) {
        self.change_setting(change, cx);
    }

    /// Where the newest change that decides what runs stands.
    pub(crate) fn snapshot_critical_save(&self) -> Option<crate::view::CriticalState> {
        self.critical_state()
    }

    /// The fields the critical-save line names.
    pub(crate) fn snapshot_critical_names(&self) -> String {
        self.critical_names()
    }

    /// The change that decides what runs not yet saved, named.
    pub(crate) fn snapshot_unsaved_setting(&self) -> Option<String> {
        let fields = self.shell.preferences.unsaved_critical();
        (!fields.is_empty()).then(|| crate::preferences::critical_names(&fields))
    }

    pub(crate) fn snapshot_close_settings(&mut self, cx: &mut Context<Self>) {
        self.close_settings_modal(cx);
    }

    /// Clears the critical save's line, as a new session would start.
    pub(crate) fn snapshot_clear_critical(&mut self, cx: &mut Context<Self>) {
        self.shell.critical = None;
        cx.notify();
    }

    pub(crate) fn snapshot_open_settings(&mut self, cx: &mut Context<Self>) {
        self.open_settings_modal(cx);
    }

    /// The platform's own termination path, as at logout.
    pub(crate) fn snapshot_shutdown_drafts(&mut self) {
        self.save_at_shutdown();
    }

    pub(crate) fn snapshot_deleting(&self, thread: &ThreadId) -> bool {
        self.shell.deletions.includes(thread)
    }

    pub(crate) fn snapshot_dismiss_notice(&mut self, cx: &mut Context<Self>) {
        self.dismiss_shell_notice(cx);
    }

    /// The active thread's composer text.
    pub(crate) fn snapshot_composer_value(&self, cx: &gpui_kit::App) -> String {
        self.input.read(cx).value().to_string()
    }

    pub(crate) fn snapshot_shell_notice(&self) -> Option<String> {
        self.shell.notice.as_ref().map(ToString::to_string)
    }

    pub(crate) fn snapshot_begin_delete(
        &mut self,
        thread: &ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_delete(thread, window, cx);
        cx.notify();
    }

    pub(crate) fn snapshot_quit(&self) -> QuitState {
        QuitState {
            waiting: self.quit_wait.is_some(),
            asking: self.quit_prompt.is_some(),
        }
    }
}
