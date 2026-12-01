//! New thread setup stays open until the engine accepts the start.

use avcode_events::PermissionMode;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Textarea;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::WorkspaceView;
use super::mode_control::mode_menu;
use super::thread_setup::Menu;
use crate::new_thread::{self, Draft, Edit, StartState};
use crate::theme::scale::{space, typography};
use crate::{permission_mode, theme};

mod harnesses;
use harnesses::demo_menu;

impl WorkspaceView {
    pub(super) fn start_form(&self, draft: &Draft, cx: &Context<Self>) -> impl IntoElement {
        let colors = cx.theme();
        let busy = draft.busy();
        let parent = draft.parent.as_ref();
        let limit = self.parent_limit(parent);
        v_flex()
            .id("new-thread-form")
            .test_support()
            .flex_1()
            .h_full()
            .min_w_0()
            .child(
                h_flex()
                    .h(theme::HEADER)
                    .flex_none()
                    .border_b_1()
                    .border_color(colors.border)
                    .px(space::MD)
                    .gap(space::SM)
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(typography::HEADING.size)
                            .child(if parent.is_some() {
                                "New child thread"
                            } else {
                                "New thread"
                            }),
                    )
                    .child(
                        Button::new("cancel-new-thread")
                            .ghost()
                            .small()
                            .label("Cancel")
                            .track_focus(&self.new_thread_cancel_focus)
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_new_thread(window, cx);
                            })),
                    ),
            )
            .children(self.start_notice(draft, cx))
            .child(
                div()
                    .id("new-thread-fields")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .max_w(theme::FORM)
                            .w_full()
                            .mx_auto()
                            .px(space::LG)
                            .py(space::SM)
                            .gap(space::SM)
                            .child(demo_menu(draft, cx))
                            .child(self.working_folder(draft, cx))
                            .child(permission_mode_field(draft, limit, cx)),
                    )
                    .child(
                        v_flex()
                            .max_w(theme::FORM)
                            .w_full()
                            .mx_auto()
                            .px(space::LG)
                            .pb(space::MD)
                            .child(self.harness_choices(draft, cx)),
                    ),
            )
            .child(self.start_footer(draft, cx))
    }

    fn start_notice(&self, draft: &Draft, cx: &Context<Self>) -> Option<Div> {
        let notice = match &draft.state {
            StartState::Rejected(notice) => notice,
            _ => draft.stop_notice.as_ref()?,
        };
        let data_folder = notice.contains("data folder");
        Some(
            v_flex()
                .items_start()
                .px(space::LG)
                .py(space::SM)
                .gap(space::XS)
                .bg(cx.theme().muted)
                .text_size(typography::SMALL.size)
                .text_color(cx.theme().danger)
                .child(notice.clone())
                .children(data_folder.then(|| {
                    Button::new("show-data-folder")
                        .ghost()
                        .small()
                        .label("Show data folder")
                        .on_click(|_, _, cx| {
                            if let Ok(path) = crate::data::application_directory() {
                                cx.reveal_path(&path);
                            }
                        })
                })),
        )
    }

    fn working_folder(&self, draft: &Draft, cx: &Context<Self>) -> Div {
        let home = std::env::home_dir();
        let path = self
            .new_thread
            .folder
            .as_ref()
            .map(|folder| new_thread::folder_label(folder, home.as_deref()));
        let error = match &draft.state {
            StartState::FolderFailed(reason) => Some(reason),
            _ => None,
        };
        let detail = path.as_deref().or_else(|| {
            (error.is_none() && draft.needs_folder()).then_some("Choose a folder before sending.")
        });
        let colors = cx.theme();
        v_flex()
            .gap(space::XS)
            .child(
                h_flex()
                    .justify_between()
                    .gap(space::SM)
                    .child(field_label("Working folder"))
                    .child(
                        h_flex()
                            .gap(space::XS)
                            .children(self.recent_folders(draft, cx))
                            .child(self.folder_button(draft, path.as_deref(), cx)),
                    ),
            )
            .children(detail.map(|detail| {
                div()
                    .truncate()
                    .text_size(typography::SMALL.size)
                    .text_color(colors.muted_foreground)
                    .child(detail.to_owned())
            }))
            .children(error.map(|error| {
                div()
                    .text_size(typography::SMALL.size)
                    .text_color(colors.danger)
                    .child(error.clone())
            }))
    }

    fn recent_folders(&self, draft: &Draft, cx: &Context<Self>) -> Option<impl IntoElement> {
        let folders = self.shell.preferences.value.recent_folders.clone();
        let view = cx.weak_entity();
        if folders.is_empty() {
            return None;
        }
        Some(
            Button::new("recent-folders")
                .ghost()
                .small()
                .label("Recent")
                .dropdown_caret(true)
                .disabled(draft.busy())
                .dropdown_menu(move |menu, _, _| {
                    let home = std::env::home_dir();
                    folders.iter().fold(menu, |menu, folder| {
                        let label =
                            new_thread::folder_label(std::path::Path::new(folder), home.as_deref());
                        let folder = folder.clone();
                        let view = view.clone();
                        menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                            let _ =
                                view.update(cx, |this, cx| this.recent_folder(folder.clone(), cx));
                        }))
                    })
                })
                .on_open_change(
                    cx.listener(|this, open, _, _| this.menu_changed(Menu::RecentFolders, *open)),
                ),
        )
    }

    fn folder_button(&self, draft: &Draft, path: Option<&str>, cx: &Context<Self>) -> Button {
        let button = Button::new("choose-folder")
            .track_focus(&self.new_thread_folder_focus)
            .secondary()
            .small()
            .flex_none()
            .label(if path.is_some() {
                "Change folder…"
            } else {
                "Choose folder…"
            })
            .accessibility_label(path.map_or_else(
                || "Choose working folder".into(),
                |path| format!("Change working folder, {path}"),
            ))
            .disabled(draft.busy())
            .on_click(cx.listener(|this, _, window, cx| this.choose_folder(window, cx)));
        match path {
            Some(path) => button.tooltip(path.to_owned()),
            None => button,
        }
    }

    fn start_footer(&self, draft: &Draft, cx: &Context<Self>) -> Div {
        h_flex()
            .flex_none()
            .w_full()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .items_end()
                    .max_w(theme::FORM)
                    .w_full()
                    .mx_auto()
                    .px(space::LG)
                    .py(space::SM)
                    .gap(space::MD)
                    .child(
                        div().flex_1().min_w_0().child(
                            Textarea::new(&self.draft_input.entity)
                                .aria_label("First message")
                                .disabled(draft.busy()),
                        ),
                    )
                    .child(self.start_action(draft, cx)),
            )
    }

    fn start_action(&self, draft: &Draft, cx: &Context<Self>) -> Button {
        let button = Button::new("start-new-thread")
            .track_focus(&self.new_thread_submit_focus)
            .flex_none();
        match &draft.state {
            StartState::Starting {
                prompt: Some(_),
                stop,
                ..
            } => button
                .secondary()
                .label(if stop.active() { "Stopping…" } else { "Stop" })
                .disabled(stop.active())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.stop_opening(cx);
                })),
            state => button
                .primary()
                .label(if matches!(state, StartState::Starting { .. }) {
                    "Starting…"
                } else {
                    "Send"
                })
                .disabled(draft.busy() || self.conversation.disconnected)
                .on_click(cx.listener(|this, _, window, cx| this.submit_new_thread(window, cx))),
        }
    }
}

fn permission_mode_field(draft: &Draft, limit: PermissionMode, cx: &Context<WorkspaceView>) -> Div {
    let mode = draft.mode.min(limit);
    v_flex()
        .gap(space::XS)
        .child(
            h_flex()
                .justify_between()
                .gap(space::SM)
                .child(field_label("Permission mode"))
                .child(mode_menu(
                    Button::new("new-permission-mode")
                        .small()
                        .label(permission_mode::label(mode))
                        .disabled(draft.busy()),
                    mode,
                    limit,
                    None,
                    cx,
                )),
        )
        .child(
            div()
                .text_size(typography::SMALL.size)
                .text_color(cx.theme().muted_foreground)
                .child(permission_mode::meaning(mode)),
        )
}

fn field_label(label: &'static str) -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(typography::LABEL.size)
        .child(label)
}
