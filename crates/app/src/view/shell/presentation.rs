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
