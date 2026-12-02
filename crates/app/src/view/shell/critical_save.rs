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

/// What the window remembers itself; everything else is read from the
/// one owner of pending critical fields, the preferences writer.
#[derive(Default)]
pub(in crate::view) struct CriticalSave {
    /// A critical change was made this session: once nothing is pending,
    /// Settings says it is saved.
    changed: bool,
    /// Fields a previous run did not write before the platform ended it,
    /// named; told in Settings until the person closes it.
    lost: Vec<String>,
}

impl WorkspaceView {
    /// Applies a preference change; one that decides what runs is shown
    /// as a save until a write covers it.
    pub(in crate::view) fn change_setting(&mut self, change: Change, cx: &mut Context<Self>) {
        let critical = change.critical().is_some();
        self.shell.preference(change);
        if critical {
            self.shell.critical.get_or_insert_default().changed = true;
        }
        cx.notify();
    }

    /// Retry: writes the current value again for every field still
    /// pending. With nothing pending the line already says saved.
    pub(crate) fn retry_critical_save(&mut self, cx: &mut Context<Self>) {
        self.shell.preferences.retry_critical();
        cx.notify();
    }

    /// Settings opens: each field a previous run left unsaved at its end is
    /// told, unless the file holds its intended value after all. The rows
    /// are then removed; the words stay until Settings closes.
    pub(in crate::view) fn tell_settings_left_at_exit(&mut self) {
        for (key, field, intended) in self.conversation.drafts.settings_left_at_exit() {
            self.conversation.drafts.forget_row(&key);
            let Some(field) = crate::preferences::Critical::from_key(&field) else {
                continue;
            };
            if field.value_in(&self.shell.preferences.value) != intended {
                self.shell
                    .critical
                    .get_or_insert_default()
                    .lost
                    .push(field.name());
            }
        }
    }

    /// Settings closed: what it told about a previous run is gone.
    pub(in crate::view) fn settings_closed(&mut self) {
        if let Some(save) = &mut self.shell.critical {
            save.lost.clear();
        }
    }

    /// Where the saves stand, read from the writer's pending fields: saving,
    /// not saved (the writer failed, or nothing is being saved), or saved
    /// once a write has covered every field.
    pub(in crate::view) fn critical_state(&self) -> Option<State> {
        let save = self.shell.critical.as_ref()?;
        if !save.lost.is_empty() {
            return Some(State::LostAtExit);
        }
        let preferences = &self.shell.preferences;
        if !preferences.unsaved_critical().is_empty() {
            return Some(if preferences.failing() {
                State::NotSaved(preferences.unsaved_reason())
            } else {
                State::Saving
            });
        }
        save.changed.then_some(State::Saved)
    }

    /// The fields the line names.
    pub(in crate::view) fn critical_names(&self) -> String {
        match &self.shell.critical {
            Some(save) if !save.lost.is_empty() => save.lost.join(" and "),
            _ => crate::preferences::critical_names(&self.shell.preferences.unsaved_critical()),
        }
    }

    /// The save's line: in Settings always, elsewhere while it is saving
    /// or not saved.
    pub(in crate::view) fn critical_save_line(
        &self,
        in_settings: bool,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let palette = Palette::of(cx);
        let names = self.critical_names();
        let (text, tone, retry) = match &self.critical_state()? {
            State::Saving => (format!("Saving {names}…"), StateKind::Attention, false),
            State::Saved if in_settings => ("Saved.".to_owned(), StateKind::Success, false),
            State::Saved => return None,
            State::LostAtExit if in_settings => (
                format!(
                    "Your last change to {names} wasn’t saved before avcode closed. The setting below is the one in use; choose it again if it isn’t what you want."
                ),
                StateKind::Attention,
                false,
            ),
            State::LostAtExit => return None,
            State::NotSaved(reason) => (
                format!("Not saved: {names}. {reason}."),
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
