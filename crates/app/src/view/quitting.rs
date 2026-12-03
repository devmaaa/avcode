//! Quitting: a confirmation when work is in progress, then one tracked
//! operation through two bounded waits, the drafts' and the preferences'.
//! It ends the app only when the latest draft revision is saved and no
//! change that decides what runs is unsaved, or when the person chose to
//! quit without saving. Past a bound, on a failed save, on text accepted
//! meanwhile, or on a second quit request, it comes back to one choice:
//! keep avcode open, retry, or quit without saving, which stops waiting:
//! what has not started is not written, and a write the disk is already
//! doing may still land. The text stays in memory throughout. No callback of an earlier phase can end the app: each
//! checks it still owns the quit ([`WorkspaceView::finish_quit`]).
//!
//! Every cooperative way to end the app comes here: the menu, ⌘Q, and
//! closing the last window ([`crate::startup`]). The termination avcode
//! cannot refuse goes through [`crate::composer::drafts::DraftFile::save_at_shutdown`],
//! for the drafts only: a setting changed moments before is whatever the
//! preferences file holds at the next start.

use std::cell::Cell;
use std::rc::Rc;

use avcode_events::RequestId;
use gpui_kit::*;

use super::WorkspaceView;
use super::draft_saves::{Saved, WRITER_BOUND, Within};

/// What a quit asks about: what is actually unsaved, drafts, a named
/// setting, or both.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Reason {
    /// The drafts: not saved, or not yet; none when they are saved.
    drafts: Option<Saved>,
    /// A change that decides what runs, not on disk, named.
    setting: Option<String>,
    /// A change already on disk that a write still running may replace
    /// with an earlier choice, named.
    replaceable: Option<String>,
}

impl WorkspaceView {
    pub(crate) fn confirm_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.quit_prompt.is_some() {
            return;
        }
        if self.quit_wait.is_some() {
            // Asked again while the quit waits: say what it waits for.
            let drafts = self.conversation.drafts.dirty().then_some(Saved::NotYet);
            self.quit_choice(drafts, window, cx);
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

    /// The drafts' phase: saves every edit within [`WRITER_BOUND`]. `retry`
    /// also tries a store that was unreadable at startup again.
    fn save_then_quit(&mut self, retry: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.new_thread.draft.is_some() {
            self.persist_first_editor(window, cx);
        } else {
            self.changed_draft(window, cx);
        }
        let drafts = &self.conversation.drafts;
        if !retry && drafts.unreadable() && drafts.dirty() {
            self.quit_choice(Some(Saved::Failed), window, cx);
            return;
        }
        let revision = drafts.revision();
        let wait = self.request_id();
        self.quit_wait = Some(wait);
        let then: Within = Box::new(move |view, saved, window, cx| {
            if view.quit_wait != Some(wait) {
                return;
            }
            match after_flush(saved, revision, view.conversation.drafts.revision()) {
                AfterFlush::Choose(saved) => view.quit_choice(Some(saved), window, cx),
                AfterFlush::Quit => view.wait_for_preferences(wait, revision, window, cx),
                AfterFlush::CheckNewerDraft => view.save_then_quit(retry, window, cx),
            }
        });
        self.save_drafts_within(then, window, cx);
    }

    /// The preferences' phase, still the same quit: it waits for the
    /// writer within the bound, then [`Self::finish_quit`] decides.
    fn wait_for_preferences(
        &mut self,
        wait: RequestId,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(answer) = self.shell.preferences.ask_flush() else {
            self.finish_quit(wait, revision, window, cx);
            return;
        };
        let decided = Rc::new(Cell::new(false));
        let answered = Rc::clone(&decided);
        cx.spawn_in(window, async move |view, cx| {
            let _ = answer.await;
            if !answered.replace(true) {
                let _ = view.update_in(cx, |view, window, cx| {
                    view.finish_quit(wait, revision, window, cx);
                });
            }
        })
        .detach();
        cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(WRITER_BOUND).await;
            if !decided.replace(true) {
                let _ = view.update_in(cx, |view, window, cx| {
                    view.finish_quit(wait, revision, window, cx);
                });
            }
        })
        .detach();
    }

    /// The one place a cooperative quit ends the app. Only the quit that
    /// still owns `wait` gets here; text accepted meanwhile is saved first,
    /// and an unsaved change that decides what runs asks the person.
    fn finish_quit(
        &mut self,
        wait: RequestId,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.quit_wait != Some(wait) {
            return;
        }
        let drafts = &self.conversation.drafts;
        if drafts.revision() != revision || drafts.dirty() {
            self.save_then_quit(false, window, cx);
            return;
        }
        if !self.shell.preferences.unsaved_critical().is_empty() {
            self.quit_choice(None, window, cx);
            return;
        }
        self.quit_wait = None;
        cx.quit();
    }

    /// The platform's own termination, which avcode cannot refuse: the
    /// drafts get a bounded wait. A setting still saving is not waited
    /// for: the writer goes on while the process lives, and the next start
    /// uses whatever the file holds.
    pub(super) fn save_at_shutdown(&mut self) {
        let deadline = std::time::Instant::now() + WRITER_BOUND;
        self.conversation.drafts.save_at_shutdown(deadline);
    }

    /// Asks the person, naming what is unsaved: `drafts` as the drafts'
    /// phase found them, and any setting not yet on disk.
    fn quit_choice(&mut self, drafts: Option<Saved>, window: &mut Window, cx: &mut Context<Self>) {
        let preferences = &self.shell.preferences;
        let replaceable = preferences.replaceable_critical();
        let missing: Vec<_> = preferences
            .unsaved_critical()
            .into_iter()
            .filter(|field| !replaceable.contains(field))
            .collect();
        let named = |fields: &[_]| {
            Some(crate::preferences::critical_names(fields)).filter(|names| !names.is_empty())
        };
        let reason = Reason {
            drafts,
            setting: named(&missing),
            replaceable: named(&replaceable),
        };
        // A waiting quit ends here: the person decides what happens next,
        // and every callback of the waits it had finds it gone.
        self.quit_wait = None;
        let (title, detail) = quit_words(&reason);
        let answer = window.prompt(
            PromptLevel::Warning,
            &title,
            Some(&detail),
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
                            // Retry writes an unsaved setting again too.
                            view.retry_critical_save(cx);
                            view.save_then_quit(true, window, cx);
                        }
                        Some(QuitDraftChoice::ShowFolder) => {
                            if let Ok(path) = crate::data::application_directory() {
                                cx.reveal_path(&path);
                            }
                        }
                        Some(QuitDraftChoice::Discard) => {
                            // Stops waiting: never held by a stuck disk.
                            view.conversation.drafts.quit_without_saving();
                            view.shell.preferences.discard();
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

/// What the quit says about settings: those not on disk, and those on
/// disk that a running write may still replace.
fn setting_words(reason: &Reason) -> Option<String> {
    let missing = reason.setting.as_deref().map(|what| {
        format!(
            "Your change to {what} isn’t on disk yet. If you quit without saving, avcode stops waiting for it: a change the disk is already writing may or may not be kept, so avcode may start with the earlier choice."
        )
    });
    let replaceable = reason.replaceable.as_deref().map(|what| {
        format!(
            "Your change to {what} is on disk, but a write the disk is still doing may replace it with an earlier choice; avcode writes it again once that write ends. If you quit without saving, either choice may be kept."
        )
    });
    match (missing, replaceable) {
        (None, None) => None,
        (Some(one), None) | (None, Some(one)) => Some(one),
        (Some(missing), Some(replaceable)) => Some(format!("{missing} {replaceable}")),
    }
}

fn quit_words(reason: &Reason) -> (String, String) {
    let words = setting_words(reason);
    let title = if reason.setting.is_some() {
        "A setting isn’t saved yet"
    } else {
        "A setting may still change"
    };
    match (reason.drafts, words.as_deref()) {
        (Some(Saved::NotYet), None) => (
            "Your drafts aren’t saved yet".into(),
            QUIT_DRAFT_WAITING.into(),
        ),
        (Some(Saved::Yes | Saved::Failed), None) => (
            "Couldn’t save your drafts".into(),
            QUIT_DRAFT_WARNING.into(),
        ),
        (None, Some(words)) => (
            title.into(),
            format!("{words} Keep avcode open, or retry."),
        ),
        (Some(drafts), Some(words)) => {
            let first = match drafts {
                Saved::NotYet => QUIT_DRAFT_WAITING,
                Saved::Yes | Saved::Failed => QUIT_DRAFT_WARNING,
            };
            (
                "Your drafts and a setting aren’t saved".into(),
                format!("{first} {words}"),
            )
        }
        (None, None) => (
            "avcode is still saving".into(),
            "Your drafts are saved; avcode is finishing writing its settings. Keep avcode open a moment, or retry."
                .into(),
        ),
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

    #[::core::prelude::v1::test]
    fn the_quit_choice_names_the_setting_and_promises_no_discard() {
        let setting = Some("an installation pin".to_owned());
        let (title, detail) = quit_words(&Reason {
            drafts: None,
            setting: setting.clone(),
            replaceable: None,
        });
        assert!(title.contains("setting") && detail.contains("an installation pin"));
        // A write already handed to the disk may land: no promise of a
        // discard, only that avcode stops waiting.
        assert!(detail.contains("may or may not be kept"));
        assert!(!detail.contains("discard") && !detail.contains("hasn’t been saved"));
        assert!(
            !detail.contains("draft"),
            "a setting alone does not mention drafts"
        );
        let (title, detail) = quit_words(&Reason {
            drafts: Some(Saved::NotYet),
            setting,
            replaceable: None,
        });
        assert!(title.contains("drafts and a setting"));
        assert!(detail.contains("draft edits") && detail.contains("an installation pin"));
        let (_, detail) = quit_words(&Reason {
            drafts: Some(Saved::NotYet),
            setting: None,
            replaceable: None,
        });
        assert!(!detail.contains("change to"));
    }

    #[::core::prelude::v1::test]
    fn a_setting_a_running_write_may_replace_is_told_apart() {
        let (title, detail) = quit_words(&Reason {
            drafts: None,
            setting: None,
            replaceable: Some("the installation chosen for Codex".into()),
        });
        assert_eq!(title, "A setting may still change");
        assert!(detail.contains("is on disk, but a write the disk is still doing may replace it"));
        assert!(!detail.contains("isn’t on disk"));
    }
}
