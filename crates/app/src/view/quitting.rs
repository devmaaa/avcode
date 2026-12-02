//! Quitting: a confirmation when work is in progress, then the drafts and
//! preferences saved within a bound. A quit is never left pending without a
//! word: past the bound, or on a failed save, the person chooses to keep
//! avcode open, retry, or quit without saving, and the text stays in memory
//! meanwhile. A second quit request while one waits brings the same choice.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::*;

use super::WorkspaceView;
use super::draft_saves::{Saved, WRITER_BOUND, Within};

impl WorkspaceView {
    pub(crate) fn confirm_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.quit_prompt.is_some() {
            return;
        }
        if self.quit_wait.is_some() {
            // Asked again while the drafts are being saved: say why it waits.
            self.draft_save_failed_to_quit(Saved::NotYet, window, cx);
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
        self.save_then_quit(false, window, cx);
    }

    /// Saves every edit, within [`WRITER_BOUND`], then quits. `retry`
    /// also tries a store that was unreadable at startup again.
    fn save_then_quit(&mut self, retry: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.new_thread.draft.is_some() {
            self.persist_first_editor(window, cx);
        } else {
            self.changed_draft(window, cx);
        }
        let drafts = &self.conversation.drafts;
        if !retry && drafts.unreadable() && drafts.dirty() {
            self.draft_save_failed_to_quit(Saved::Failed, window, cx);
            return;
        }
        let revision = drafts.revision();
        let wait = self.request_id();
        self.quit_wait = Some(wait);
        let then: Within = Box::new(move |view, saved, window, cx| {
            if view.quit_wait != Some(wait) {
                return;
            }
            view.quit_wait = None;
            match after_flush(saved, revision, view.conversation.drafts.revision()) {
                AfterFlush::Choose(saved) => view.draft_save_failed_to_quit(saved, window, cx),
                AfterFlush::Quit => view.quit_saved(window, cx),
                AfterFlush::CheckNewerDraft => view.quit_after_saving(window, cx),
            }
        });
        self.save_drafts_within(then, window, cx);
    }

    /// The drafts are saved: the preferences get the same bound, then the
    /// app quits. A preference not saved in time is the window's size or
    /// selection, not the person's text, so it never holds the quit.
    fn quit_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(answer) = self.shell.preferences.ask_flush() else {
            cx.quit();
            return;
        };
        let quit = Rc::new(Cell::new(false));
        let answered = Rc::clone(&quit);
        cx.spawn_in(window, async move |_, cx| {
            if answer.await.is_some_and(|saved| saved.is_err()) {
                log::warn!("Quitting with the latest preferences unsaved");
            }
            if !answered.replace(true) {
                let _ = cx.update(|_, cx| cx.quit());
            }
        })
        .detach();
        cx.spawn_in(window, async move |_, cx| {
            cx.background_executor().timer(WRITER_BOUND).await;
            if !quit.replace(true) {
                log::warn!("Quitting before the preferences were saved");
                let _ = cx.update(|_, cx| cx.quit());
            }
        })
        .detach();
    }

    fn draft_save_failed_to_quit(
        &mut self,
        saved: Saved,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A waiting quit ends here: the person decides what happens next.
        self.quit_wait = None;
        let (title, detail) = quit_words(saved);
        let answer = window.prompt(
            PromptLevel::Warning,
            title,
            Some(detail),
            &quit_draft_buttons(),
            cx,
        );
        self.quit_prompt = Some(cx.spawn_in(window, async move |view, cx| {
            let answer = answer.await;
            let _ = cx.update(|window, cx| {
                view.update(cx, |view, cx| {
                    view.quit_prompt = None;
                    match answer.ok().map(quit_draft_choice) {
                        Some(QuitDraftChoice::Retry) => view.save_then_quit(true, window, cx),
                        Some(QuitDraftChoice::ShowFolder) => {
                            if let Ok(path) = crate::data::application_directory() {
                                cx.reveal_path(&path);
                            }
                        }
                        Some(QuitDraftChoice::Discard) => {
                            // Never waits on a writer stuck on the disk.
                            view.conversation.drafts.abandon();
                            cx.quit();
                        }
                        _ => {}
                    }
                })
            });
        }));
    }
}

const QUIT_DRAFT_WARNING: &str = "If you quit without saving, you’ll lose any unsaved draft edits. Keep avcode open to copy them or check that the data folder is writable and has free space.";
const QUIT_DRAFT_WAITING: &str = "The disk hasn’t answered yet. Your text is kept in avcode while it stays open. If you quit without saving, you’ll lose any unsaved draft edits.";

fn quit_words(saved: Saved) -> (&'static str, &'static str) {
    match saved {
        Saved::NotYet => ("Your drafts aren’t saved yet", QUIT_DRAFT_WAITING),
        Saved::Yes | Saved::Failed => ("Couldn’t save your drafts", QUIT_DRAFT_WARNING),
    }
}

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
    /// Not saved, or not yet: the person chooses.
    Choose(Saved),
    Quit,
    CheckNewerDraft,
}

fn after_flush(saved: Saved, flushed: u64, current: u64) -> AfterFlush {
    if saved != Saved::Yes {
        AfterFlush::Choose(saved)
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
        assert_eq!(
            after_flush(Saved::Failed, 2, 2),
            AfterFlush::Choose(Saved::Failed)
        );
        assert_eq!(
            after_flush(Saved::NotYet, 2, 2),
            AfterFlush::Choose(Saved::NotYet)
        );
        assert_eq!(after_flush(Saved::Yes, 2, 3), AfterFlush::CheckNewerDraft);
        assert_eq!(after_flush(Saved::Yes, 3, 3), AfterFlush::Quit);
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
        assert!(QUIT_DRAFT_WAITING.contains("kept in avcode"));
    }
}
