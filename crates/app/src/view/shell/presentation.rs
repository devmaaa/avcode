//! Connect local preferences to window presentation.

use gpui_kit::*;

use super::WorkspaceView;
use crate::preferences::{self, Appearance};
use crate::theme;

impl WorkspaceView {
    /// Starts the window's clocks ([`super::clock`]) on `now_ms`.
    pub(in crate::view) fn start_sidebar_clock(
        &mut self,
        now_ms: impl Fn() -> u64 + 'static,
        cx: &mut Context<Self>,
    ) {
        self.start_clocks(now_ms, cx);
    }

    /// A failed preferences save is told once, in the shell's notice,
    /// until a save succeeds again; a write that clears a pending critical
    /// field repaints the window, so a "Not saved" line follows the file
    /// even while the app is idle. The wait holds no thread and no timer.
    pub(in crate::view) fn watch_preference_failures(&mut self, cx: &mut Context<Self>) {
        let Some(mut events) = self.shell.preferences.events() else {
            return;
        };
        self.shell.preference_failures = Some(cx.spawn(async move |view, cx| {
            while let Some(event) = (&mut events).await {
                let told = view.update(cx, |view, cx| {
                    if let crate::data::PreferenceEvent::Failure(error) = event {
                        view.shell.notice = Some(preference_failure(&error).into());
                    }
                    cx.notify();
                });
                if told.is_err() {
                    break;
                }
            }
        }));
    }

    pub(crate) fn observe_appearance(view: &Entity<Self>, window: &mut Window) {
        let view = view.downgrade();
        window
            .observe_window_appearance(move |window, cx| {
                if let Some(view) = view.upgrade()
                    && view.read(cx).shell.preferences.value.appearance == Appearance::System
                {
                    theme::apply_appearance(Appearance::System, window, cx);
                }
            })
            .detach();
    }

    pub(in crate::view) fn change_preference(
        &mut self,
        change: preferences::Change,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let appearance = match change {
            preferences::Change::Appearance(choice) => Some(choice),
            _ => None,
        };
        self.shell.preference(change);
        if let Some(appearance) = appearance {
            theme::apply_appearance(appearance, window, cx);
        }
        cx.notify();
    }
}

fn preference_failure(error: &str) -> String {
    format!(
        "Couldn’t save your window settings ({error}). They apply until avcode quits; check that the data folder is writable."
    )
}
