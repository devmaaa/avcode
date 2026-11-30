//! Connect local preferences to window presentation.

use gpui_kit::*;

use super::{Change, WorkspaceView};
use crate::preferences::{self, Appearance};
use crate::theme;

impl WorkspaceView {
    pub(in crate::view) fn start_sidebar_clock(
        &mut self,
        now_ms: impl Fn() -> u64 + 'static,
        cx: &mut Context<Self>,
    ) {
        self.update_sidebar_time(now_ms(), cx);
        self.shell.clock = Some(cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(60))
                    .await;
                if view
                    .update(cx, |view, cx| {
                        view.update_sidebar_time(now_ms(), cx);
                        view.check_working_folders(true, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    pub(in crate::view) fn update_sidebar_time(&mut self, now: u64, cx: &mut Context<Self>) {
        self.shell.apply(Change::Clock(now));
        if self.shell.preferences.value.sidebar_visible && !self.shell.summaries.is_empty() {
            cx.notify();
        }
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
