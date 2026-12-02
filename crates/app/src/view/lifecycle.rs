//! Closing the selected thread and confirming a quit with work in progress.

use gpui_kit::*;

use super::WorkspaceView;
use crate::preferences;

impl WorkspaceView {
    pub(super) fn close_selected_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.park_draft_preview(window, cx);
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
        self.quit_prompt = Some(cx.spawn_in(window, async move |view, cx| {
            let confirmed = matches!(answer.await, Ok(1));
            let _ = cx.update(|window, cx| {
                view.update(cx, |view, cx| {
                    view.quit_prompt = None;
                    if confirmed {
                        view.quit_after_saving(window, cx);
                    }
                })
            });
        }));
    }

    pub(crate) fn quit_after_saving(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.new_thread.draft.is_some() {
            self.persist_first_editor(window, cx);
        } else {
            self.changed_draft(window, cx);
        }
        let flushed = self.conversation.drafts.flush_in_background(cx);
        let revision = self.conversation.drafts.revision();
        self.quit_prompt = Some(cx.spawn_in(window, async move |view, cx| {
            let saved = flushed.await.is_ok();
            let _ = cx.update(|window, cx| {
                view.update(cx, |view, cx| {
                    view.quit_prompt = None;
                    match after_flush(saved, revision, view.conversation.drafts.revision()) {
                        AfterFlush::Failed => view.draft_save_failed_to_quit(window, cx),
                        AfterFlush::Quit => cx.quit(),
                        AfterFlush::CheckNewerDraft => view.quit_after_saving(window, cx),
                    }
                })
            });
        }));
    }

    fn draft_save_failed_to_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            PromptLevel::Warning,
            "Couldn’t save your drafts",
            Some("Your drafts are still open. Check that the data folder is writable and has free space, then try again."),
            &["Keep avcode open", "Retry and quit", "Show data folder"],
            cx,
        );
        self.quit_prompt = Some(cx.spawn_in(window, async move |view, cx| {
            let answer = answer.await;
            let _ = cx.update(|window, cx| {
                view.update(cx, |view, cx| {
                    view.quit_prompt = None;
                    match answer {
                        Ok(1) => view.quit_after_saving(window, cx),
                        Ok(2) => {
                            if let Ok(path) = crate::data::application_directory() {
                                cx.reveal_path(&path);
                            }
                        }
                        _ => {}
                    }
                })
            });
        }));
    }
}

#[derive(Debug, PartialEq, Eq)]
enum AfterFlush {
    Failed,
    Quit,
    CheckNewerDraft,
}

fn after_flush(saved: bool, flushed: u64, current: u64) -> AfterFlush {
    if !saved {
        AfterFlush::Failed
    } else if flushed == current {
        AfterFlush::Quit
    } else {
        AfterFlush::CheckNewerDraft
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn quit_requires_a_successful_flush_of_the_current_revision() {
        assert_eq!(after_flush(false, 2, 2), AfterFlush::Failed);
        assert_eq!(after_flush(true, 2, 3), AfterFlush::CheckNewerDraft);
        assert_eq!(after_flush(true, 3, 3), AfterFlush::Quit);
    }
}
