//! Closing the selected thread and confirming a quit with work in progress.

use gpui_kit::*;

use super::WorkspaceView;
use super::draft_saves::{Saved, Within};
use crate::preferences;

impl WorkspaceView {
    pub(super) fn close_selected_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.park_draft_preview(window, cx);
        self.try_save_drafts(window, cx);
        self.active = None;
        self.shell.preference(preferences::Change::Selected(None));
        base::TextSelection::clear(window, cx);
        if self.shell.preferences.value.sidebar_visible {
            self.focus_sidebar(window, cx);
        } else {
            window.blur(cx);
        }
        cx.notify();
    }

    pub(crate) fn allow_quit(&self) -> bool {
        self.quit_prompt.is_none()
            && self.quit_wait.is_none()
            && !self.tabs.iter().any(crate::thread_tab::ThreadTab::can_stop)
            && !self.shell.summaries.values().any(|thread| {
                !thread.pending_questions.is_empty()
                    || matches!(
                        thread.activity,
                        avcode_events::ThreadActivity::Running
                            | avcode_events::ThreadActivity::Stalled
                            | avcode_events::ThreadActivity::WaitingForPermission
                            | avcode_events::ThreadActivity::WaitingForQuestion
                    )
            })
            && !self
                .new_thread
                .draft
                .as_ref()
                .is_some_and(crate::new_thread::Draft::busy)
    }

    pub(super) fn watch_draft_save(&mut self, cx: &mut Context<Self>) {
        if self.conversation.draft_check.is_some() || !self.conversation.drafts.dirty() {
            return;
        }
        self.conversation.draft_check = Some(cx.spawn(async move |view, cx| {
            let mut wait = crate::composer::drafts::SAVE_DEADLINE;
            loop {
                cx.background_executor().timer(wait).await;
                let again = view.update(cx, |view, cx| {
                    cx.notify();
                    let drafts = &view.conversation.drafts;
                    let again = drafts.dirty() && !drafts.failed();
                    if !again {
                        view.conversation.draft_check = None;
                    }
                    again
                });
                if !matches!(again, Ok(true)) {
                    break;
                }
                wait = std::time::Duration::from_millis(25);
            }
        }));
    }

    /// Starts saving pending edits in the background; the ordinary app
    /// action that asked goes on at once ([`super::draft_saves`]).
    pub(super) fn try_save_drafts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.conversation.drafts.dirty() {
            self.save_drafts_then(None, window, cx);
            cx.notify();
        }
    }

    /// Retry: saves every edit, reopening a failed store, in the
    /// background. A disk that has not answered within the writer's bound
    /// is said so; the text stays in avcode.
    pub(in crate::view) fn retry_draft_store(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.new_thread.draft.is_some() {
            self.persist_first_editor(window, cx);
        } else {
            self.changed_draft(window, cx);
        }
        let then: Within = Box::new(|view, saved, _, cx| {
            if saved == Saved::NotYet {
                view.shell.notice = Some(RETRY_LATE.into());
                cx.notify();
            }
        });
        self.save_drafts_within(then, window, cx);
        cx.notify();
    }

    pub(super) fn load_reopened_drafts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_first_drafts(true, window, cx);
        for index in 0..self.tabs.len() {
            let text = self.conversation.drafts.get(&self.tabs[index].info.id);
            if self.tabs[index].draft.as_ref() != text {
                self.set_thread_draft(index, text.to_owned().into(), window, cx);
            }
        }
    }
}

const RETRY_LATE: &str =
    "The disk hasn’t saved your drafts yet. Your text is kept in avcode; try again in a moment.";
