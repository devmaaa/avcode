//! The Constructor Dock's triggers in the composer's bar: the permission
//! mode and the harness with its model, plus the quiet line that says why
//! the mode in force differs from the one chosen.

use avcode_events::PermissionMode;
use gpui_kit::*;

use super::WorkspaceView;
use crate::composer::bar_view::{Pill, pill};
use crate::composer::dock::bar::Fold;
use crate::composer::dock::choice;
use crate::composer::dock::shelf::Shelf;
use crate::thread_tab::ThreadTab;
use crate::{discovery, permission_mode};

impl WorkspaceView {
    /// The permission mode trigger, for the open thread or the new one.
    pub(super) fn mode_pill(&self, enabled: bool, fold: Fold, cx: &Context<Self>) -> AnyElement {
        let mode = self
            .dock_mode()
            .map(|(mode, _, _)| permission_mode::displayed(mode));
        let label = mode.map_or("Permission mode", permission_mode::label);
        let open = self.shown_shelf() == Some(Shelf::Mode);
        let caution = mode == Some(PermissionMode::FullAccess);
        let id = if self.new_thread.draft.is_some() {
            "new-permission-mode"
        } else {
            "thread-permission-mode"
        };
        pill(
            Pill {
                id,
                icon: "icons/shield.svg",
                tint: None,
                label: label.into(),
                detail: None,
                show_label: fold.mode,
                open,
                enabled,
                accessible: format!("Permission mode, {label}"),
                tooltip: if caution {
                    format!("Permission mode: {label}. Runs without asking")
                } else {
                    format!("Permission mode: {label}")
                },
                focus: self.dock.mode_trigger.clone(),
                attention: false,
            },
            cx,
        )
        .map(|pill| {
            pill.on_click(
                cx.listener(|this, _, window, cx| this.toggle_shelf(Shelf::Mode, window, cx)),
            )
        })
        .into_any_element()
    }

    /// The harness and model trigger, led by the harness's mark.
    pub(super) fn harness_pill(
        &self,
        model: Option<SharedString>,
        reasoning: Option<SharedString>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let driver = self.dock_driver();
        let harness = driver.as_ref().map_or("Choose a harness", discovery::label);
        let mark = self.dock_harness_mark(driver.as_ref(), cx);
        let label = model.unwrap_or_else(|| harness.into());
        let (accessible, tooltip) = match reasoning.as_deref() {
            Some(level) => (
                format!("Harness and model, {harness}, {label}, {level}"),
                format!("{harness} · {label} · {level}"),
            ),
            None => (
                format!("Harness and model, {harness}, {label}"),
                format!("{harness} · {label}"),
            ),
        };
        let id = if self.new_thread.draft.is_some() {
            "new-thread-harness"
        } else {
            "thread-model"
        };
        pill(
            Pill {
                id,
                icon: mark.0,
                tint: Some(mark.1),
                label,
                detail: reasoning,
                show_label: true,
                open: self.shown_shelf() == Some(Shelf::Harness),
                enabled: true,
                accessible,
                tooltip,
                focus: self.dock.harness_trigger.clone(),
                attention: false,
            },
            cx,
        )
        .map(|pill| {
            pill.on_click(
                cx.listener(|this, _, window, cx| this.toggle_shelf(Shelf::Harness, window, cx)),
            )
        })
        .into_any_element()
    }

    /// The mark of the harness the dock speaks to: a delegated thread's own
    /// harness, else its driver's; the neutral mark when there is none.
    fn dock_harness_mark(
        &self,
        driver: Option<&avcode_events::DriverSpec>,
        cx: &App,
    ) -> (&'static str, Rgba) {
        let palette = crate::theme::tokens::Palette::of(cx);
        let harness = match (self.new_thread.draft.as_ref(), self.active.as_ref()) {
            (None, Some(active)) => self
                .summary(active)
                .map(crate::surface::harness_mark::harness_of),
            _ => None,
        }
        .unwrap_or(match driver {
            Some(avcode_events::DriverSpec::Claude) => avcode_events::Harness::ClaudeCode,
            Some(avcode_events::DriverSpec::Codex) => avcode_events::Harness::Codex,
            Some(avcode_events::DriverSpec::Antigravity) => avcode_events::Harness::Antigravity,
            _ => avcode_events::Harness::Unknown,
        });
        crate::surface::harness_mark::of(harness, palette)
    }

    /// The New Thread screen's harness trigger: the chosen model and level
    /// by their catalogue names, or the harness while it chooses.
    pub(super) fn draft_harness_pill(
        &self,
        draft: &crate::new_thread::Draft,
        fold: Fold,
        cx: &Context<Self>,
    ) -> AnyElement {
        let place = self.dock_models();
        let catalogue = place
            .as_ref()
            .and_then(|place| self.tab_catalogue(place.own, Some(place)));
        let model = draft
            .choice
            .model
            .as_deref()
            .map(|id| choice::model_name(catalogue, id).into());
        let level = draft
            .choice
            .reasoning_level
            .as_deref()
            .and_then(|id| choice::level_name(catalogue, id))
            .map(SharedString::from)
            .filter(|_| fold.reasoning);
        self.harness_pill(model, level, cx)
    }

    /// Why the mode in force is not the one shown in the bar, if it is not.
    pub(super) fn mode_note(&self, tab: &ThreadTab) -> Option<SharedString> {
        let copy = tab.copy.borrow();
        copy.waiting_mode()
            .map(|mode| {
                format!(
                    "{} was requested for the next turn.",
                    permission_mode::label(mode)
                )
            })
            .or_else(|| copy.mode().explanation())
            .or_else(|| {
                (!self.can_use(&tab.info.driver)).then(|| {
                    if self.checked_harnesses.is_empty() {
                        discovery::REAL_HARNESSES_OFF.into()
                    } else {
                        "This harness wasn’t enabled for this launch.".into()
                    }
                })
            })
            .map(SharedString::from)
    }
}
