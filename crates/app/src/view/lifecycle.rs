//! Closing the selected thread and confirming a quit with work in progress.

use gpui_kit::*;

use super::WorkspaceView;
use crate::preferences;

impl WorkspaceView {
    pub(super) fn close_selected_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.active_index() {
            self.tabs[index].draft = self.input.read(cx).value();
            self.save_draft(index);
        }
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

    pub(crate) fn confirm_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.quit_prompt.is_some() {
            return;
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            "Quit avcode and stop active turns?",
            Some("The work in progress will stop. Your saved threads will be here when you reopen avcode."),
            &["Keep avcode open", "Quit and stop turns"],
            cx,
        );
        self.quit_prompt = Some(cx.spawn(async move |view, cx| {
            let confirmed = matches!(answer.await, Ok(1));
            let _ = view.update(cx, |view, cx| {
                view.quit_prompt = None;
                if confirmed {
                    view.quit_after_saving(cx);
                }
            });
        }));
    }

    pub(crate) fn quit_after_saving(&mut self, cx: &mut Context<Self>) {
        let Some(flushed) = self.conversation.drafts.flush_in_background(cx) else {
            cx.quit();
            return;
        };
        let revision = self.conversation.drafts.revision();
        self.quit_prompt = Some(cx.spawn(async move |view, cx| {
            flushed.await;
            let _ = view.update(cx, |view, cx| {
                view.quit_prompt = None;
                if view.conversation.drafts.revision() == revision {
                    cx.quit();
                } else {
                    view.quit_after_saving(cx);
                }
            });
        }));
    }
}
