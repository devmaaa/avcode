//! Closing the selected thread and confirming a quit with work in progress.

use gpui_kit::*;

use super::WorkspaceView;
use super::draft_saves::Then;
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
        if self.conversation.drafts.unreadable() && self.conversation.drafts.dirty() {
            self.draft_save_failed_to_quit(window, cx);
            return;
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
            Some(QUIT_DRAFT_WARNING),
            &quit_draft_buttons(),
            cx,
        );
        self.quit_prompt = Some(cx.spawn_in(window, async move |view, cx| {
            let answer = answer.await;
            let _ = cx.update(|window, cx| {
                view.update(cx, |view, cx| {
                    view.quit_prompt = None;
                    match answer.ok().map(quit_draft_choice) {
                        Some(QuitDraftChoice::Retry) => {
                            // A quit is under way until the save answers.
                            view.quit_prompt = Some(Task::ready(()));
                            let then: Then = Box::new(|view, saved, window, cx| {
                                view.quit_prompt = None;
                                if saved {
                                    view.quit_after_saving(window, cx);
                                } else {
                                    view.draft_save_failed_to_quit(window, cx);
                                }
                            });
                            view.retry_draft_store(Some(then), window, cx);
                        }
                        Some(QuitDraftChoice::ShowFolder) => {
                            if let Ok(path) = crate::data::application_directory() {
                                cx.reveal_path(&path);
                            }
                        }
                        Some(QuitDraftChoice::Discard) => {
                            view.conversation.drafts = Default::default();
                            cx.quit();
                        }
                        _ => {}
                    }
                })
            });
        }));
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

    /// Saves every edit, reopening a failed store, in the background;
    /// `then` learns whether it saved.
    pub(in crate::view) fn retry_draft_store(
        &mut self,
        then: Option<Then>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.new_thread.draft.is_some() {
            self.persist_first_editor(window, cx);
        } else {
            self.changed_draft(window, cx);
        }
        self.save_drafts_then(then, window, cx);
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

const QUIT_DRAFT_WARNING: &str = "If you quit without saving, you’ll lose any unsaved draft edits. Keep avcode open to copy them or check that the data folder is writable and has free space.";
fn quit_draft_buttons() -> [PromptButton; 4] {
    [
        PromptButton::cancel("Keep avcode open"),
        PromptButton::new("Retry and quit"),
        PromptButton::new("Quit without saving"),
        // macOS initially focuses the last non-cancel button for Space.
        PromptButton::new("Show data folder"),
    ]
}

#[derive(Debug, PartialEq, Eq)]
enum QuitDraftChoice {
    KeepOpen,
    Retry,
    ShowFolder,
    Discard,
}

fn quit_draft_choice(button: usize) -> QuitDraftChoice {
    match button {
        1 => QuitDraftChoice::Retry,
        2 => QuitDraftChoice::Discard,
        3 => QuitDraftChoice::ShowFolder,
        _ => QuitDraftChoice::KeepOpen,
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

    #[::core::prelude::v1::test]
    fn quitting_without_saving_is_explicit_and_never_the_default() {
        assert_eq!(quit_draft_choice(0), QuitDraftChoice::KeepOpen);
        assert_eq!(quit_draft_choice(1), QuitDraftChoice::Retry);
        let buttons = quit_draft_buttons();
        assert!(buttons[0].is_cancel());
        assert_eq!(quit_draft_choice(2), QuitDraftChoice::Discard);
        assert_eq!(buttons[2].label().as_ref(), "Quit without saving");
        let initially_focused = buttons
            .iter()
            .rposition(|button| !button.is_cancel())
            .unwrap();
        assert_eq!(
            quit_draft_choice(initially_focused),
            QuitDraftChoice::ShowFolder
        );
        assert!(QUIT_DRAFT_WARNING.contains("lose any unsaved draft edits"));
    }
}
