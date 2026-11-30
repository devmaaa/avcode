//! Permission mode choices shared by thread setup and the composer.

use avcode_events::{PermissionMode, ThreadId};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, v_flex};
use gpui_kit::*;

use super::WorkspaceView;
use super::thread_setup::Menu;
use crate::thread_tab::ThreadTab;
use crate::{discovery, permission_mode, theme};

impl WorkspaceView {
    pub(super) fn active_mode_control(
        &self,
        tab: &ThreadTab,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let copy = tab.copy.borrow();
        let mode = copy.mode();
        let effective = if copy.has_saved_mode() {
            mode.effective
        } else {
            self.summary(&tab.info.id)
                .map_or(mode.effective, |summary| summary.permission_mode)
        };
        let limit = self.parent_limit(tab.info.parent.as_ref());
        let can_run = self.can_use(&tab.info.driver);
        let can_change = tab.ready() && can_run && !self.conversation.disconnected;
        let label = if tab.ready() {
            permission_mode::label(effective)
        } else {
            "Permission mode"
        };
        v_flex()
            .items_start()
            .gap(theme::INSET)
            .child(mode_menu(
                Button::new("thread-permission-mode")
                    .small()
                    .icon(Icon::default().path("icons/shield.svg"))
                    .label(label)
                    .disabled(!can_change),
                effective,
                limit,
                Some(tab.info.id.clone()),
                cx,
            ))
            .children(
                copy.waiting_mode()
                    .map(|mode| {
                        format!(
                            "{} was requested for the next turn.",
                            permission_mode::label(mode)
                        )
                    })
                    .or_else(|| mode.explanation())
                    .or_else(|| (!can_run).then(|| discovery::REAL_HARNESSES_OFF.into()))
                    .map(|line| {
                        div()
                            .min_w_0()
                            .text_size(theme::SMALL)
                            .text_color(cx.theme().muted_foreground)
                            .child(line)
                    }),
            )
    }
}

pub(super) fn mode_menu(
    trigger: Button,
    selected: PermissionMode,
    limit: PermissionMode,
    thread: Option<ThreadId>,
    cx: &Context<WorkspaceView>,
) -> impl IntoElement {
    let selected = permission_mode::displayed(selected);
    let view = cx.weak_entity();
    let menu_kind = if thread.is_some() {
        Menu::ActiveMode
    } else {
        Menu::NewMode
    };
    let text_color = if selected == PermissionMode::FullAccess {
        cx.theme().warning
    } else {
        cx.theme().foreground
    };
    let mode = permission_mode::label(selected);
    trigger
        .secondary()
        .text_color(text_color)
        .accessibility_label(format!("Permission mode, {mode}"))
        .dropdown_caret(true)
        .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, window, _| {
            let width = theme::MODE_MENU.min(window.viewport_size().width - theme::EDGE * 2.);
            permission_mode::choices(limit).fold(menu.min_w(width).max_w(width), |menu, mode| {
                let view = view.clone();
                let thread = thread.clone();
                menu.item(
                    PopupMenuItem::element(move |_, cx| {
                        mode_option(mode, width - theme::EDGE * 3., cx)
                    })
                    .checked(mode == selected)
                    .on_click(move |_, _, cx| {
                        let _ =
                            view.update(cx, |this, cx| this.select_mode(mode, thread.as_ref(), cx));
                    }),
                )
            })
        })
        .on_open_change(cx.listener(move |this, open, _, _| this.menu_changed(menu_kind, *open)))
}

fn mode_option(mode: PermissionMode, width: Pixels, cx: &App) -> Div {
    let colors = cx.theme();
    let label_color = if mode == PermissionMode::FullAccess {
        colors.warning
    } else {
        colors.foreground
    };
    v_flex()
        .w(width)
        .whitespace_normal()
        .line_height(theme::MENU_LINE)
        .py(theme::INSET)
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(label_color)
                .child(permission_mode::label(mode)),
        )
        .child(
            div()
                .text_size(theme::SMALL)
                .text_color(colors.muted_foreground)
                .child(permission_mode::meaning(mode)),
        )
}
