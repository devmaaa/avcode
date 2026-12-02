//! A change that decides what runs (an installation pin, the harness
//! chosen for a folder) is a visible save: where it was made, it shows as
//! saving, then saved, or not saved with the reason and Retry. While it is
//! not saved nothing presents it as saved, and a quit names it.

use gpui_kit::component::button::Button;
use gpui_kit::component::{Sizable as _, h_flex};
use gpui_kit::*;

use super::WorkspaceView;
use crate::preferences::Change;
use crate::surface::texture_button::{self, Tone};
use crate::theme::scale::{radius, space, typography};
use crate::theme::tokens::{Palette, StateKind};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Saving,
    Saved,
    NotSaved(String),
    /// Still not written when the platform ended avcode last time; the
    /// value now in use is the earlier one. Told once, in Settings.
    LostAtExit,
}

pub(in crate::view) struct CriticalSave {
    what: &'static str,
    pub(in crate::view) state: State,
    _answer: Option<Task<()>>,
}

impl WorkspaceView {
    /// Applies a preference change; one that decides what runs is shown
    /// as a save until it is written.
    pub(in crate::view) fn change_setting(&mut self, change: Change, cx: &mut Context<Self>) {
        let critical = change.critical();
        self.shell.preference(change);
        if let Some(what) = critical {
            self.watch_critical(what, cx);
        }
    }

    /// Retry: writes the unsaved critical change again. A value already on
    /// disk (a later save wrote the whole file) is reported saved.
    pub(crate) fn retry_critical_save(&mut self, cx: &mut Context<Self>) {
        let Some(what) = self.shell.preferences.unsaved_critical() else {
            if let Some(save) = &mut self.shell.critical
                && matches!(save.state, State::NotSaved(_))
            {
                save.state = State::Saved;
                cx.notify();
            }
            return;
        };
        self.shell.preferences.retry_critical();
        self.watch_critical(what, cx);
    }

    fn watch_critical(&mut self, what: &'static str, cx: &mut Context<Self>) {
        let answer = self.shell.preferences.ask_flush();
        let Some(answer) = answer else {
            let reason = self.shell.preferences.unsaved_reason();
            self.shell.critical = Some(CriticalSave {
                what,
                state: State::NotSaved(reason),
                _answer: None,
            });
            cx.notify();
            return;
        };
        let task = cx.spawn(async move |view, cx| {
            let _ = answer.await;
            let _ = view.update(cx, |view, cx| {
                let preferences = &view.shell.preferences;
                let state = match preferences.unsaved_critical() {
                    None => State::Saved,
                    Some(_) => State::NotSaved(preferences.unsaved_reason()),
                };
                if let Some(save) = &mut view.shell.critical {
                    save.state = state;
                }
                cx.notify();
            });
        });
        self.shell.critical = Some(CriticalSave {
            what,
            state: State::Saving,
            _answer: Some(task),
        });
        cx.notify();
    }

    /// Settings opens: a critical change recorded at the last shutdown as
    /// still unsaved is told once, unless the file holds it after all.
    pub(in crate::view) fn tell_settings_left_at_exit(&mut self) {
        let current = self.shell.preferences.value.encode();
        for (key, what, intended) in self.conversation.drafts.settings_left_at_exit() {
            self.conversation.drafts.forget_row(&key);
            if intended == current {
                continue;
            }
            if let Some(what) = crate::preferences::critical_name(&what) {
                self.shell.critical = Some(CriticalSave {
                    what,
                    state: State::LostAtExit,
                    _answer: None,
                });
            }
        }
    }

    /// Where the save stands, following the file: "not saved" turns to
    /// saved once any later write has put the value on disk.
    pub(in crate::view) fn critical_state(&self) -> Option<State> {
        let save = self.shell.critical.as_ref()?;
        Some(match &save.state {
            State::NotSaved(_) if self.shell.preferences.unsaved_critical().is_none() => {
                State::Saved
            }
            state => state.clone(),
        })
    }

    /// The save's line: in Settings always, elsewhere while it is saving
    /// or not saved.
    pub(in crate::view) fn critical_save_line(
        &self,
        in_settings: bool,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let save = self.shell.critical.as_ref()?;
        let palette = Palette::of(cx);
        let (text, tone, retry) = match &self.critical_state()? {
            State::Saving => (
                format!("Saving {}…", save.what),
                StateKind::Attention,
                false,
            ),
            State::Saved if in_settings => {
                (format!("Saved {}.", save.what), StateKind::Success, false)
            }
            State::Saved => return None,
            State::LostAtExit if in_settings => (
                format!(
                    "Your last change to {} wasn’t saved before avcode closed. The setting below is the one in use; choose it again if it isn’t what you want.",
                    save.what
                ),
                StateKind::Attention,
                false,
            ),
            State::LostAtExit => return None,
            State::NotSaved(reason) => (
                format!("Not saved: {}. {reason}.", save.what),
                StateKind::Failure,
                true,
            ),
        };
        let retry = retry.then(|| {
            let button = Button::new("retry-critical-save")
                .small()
                .label("Retry")
                .on_click(cx.listener(|view, _, _, cx| view.retry_critical_save(cx)));
            texture_button::adopt("retry-critical-save", button, Tone::Raised, radius::SM, cx)
        });
        let line = h_flex()
            .id("critical-save")
            .test_support()
            .gap(space::SM)
            .px(space::MD)
            .py(space::XS)
            .text_size(typography::SMALL.size)
            .text_color(palette.state.tone(tone).foreground)
            .child(div().flex_1().min_w_0().child(text))
            .children(retry);
        Some(line.into_any_element())
    }
}
