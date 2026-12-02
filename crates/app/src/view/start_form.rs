//! The New Thread screen: a quiet heading in the middle, and at the foot
//! the same grounded dock as a thread, whose bar holds the working folder,
//! the permission mode and the harness. Each opens its tucked shelf.

use gpui_kit::component::button::Button;
use gpui_kit::component::input::Textarea;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::WorkspaceView;
use crate::composer::bar_view::{Pill, pill};
use crate::composer::dock::bar;
use crate::composer::dock::shelf::Shelf;
use crate::composer::{self, Bar};
use crate::new_thread::{self, Draft, StartState};
use crate::surface::texture_button::{self, Dress, Scale, Tone};
use crate::theme;
use crate::theme::scale::{column, dock, icon, overlay, radius, space, typography};
use crate::theme::tokens::Palette;

impl WorkspaceView {
    pub(super) fn start_form(
        &self,
        draft: &Draft,
        width: Pixels,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let busy = draft.busy();
        let first_locked = self.first_draft_locked();
        let parent = draft.parent.as_ref();
        let fold = bar::fold(f32::from(
            width.min(column::WIDTH) - column::gutter(window.viewport_size().width) * 2.,
        ));
        v_flex()
            .id("new-thread-form")
            .test_support()
            .flex_1()
            .h_full()
            .min_w_0()
            .relative()
            .child(
                h_flex().absolute().top(space::SM).right(space::MD).child(
                    texture_button::adopt_dressed(
                        "cancel-new-thread",
                        Button::new("cancel-new-thread")
                            .small()
                            .label(if parent.is_some() {
                                "Cancel child thread"
                            } else {
                                "Cancel"
                            })
                            .tooltip("Cancel · Esc")
                            .track_focus(&self.new_thread_cancel_focus)
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_new_thread(window, cx);
                            })),
                        Dress::new(Tone::Ghost, Scale::Small).unavailable(busy),
                        radius::SM,
                        cx,
                    ),
                ),
            )
            .children(self.start_notice(draft, cx))
            .children(self.recover_first_button(draft, cx))
            .child(self.start_heading(draft, cx))
            .child(
                v_flex()
                    .flex_none()
                    .w_full()
                    .max_w(column::WIDTH)
                    .mx_auto()
                    .px(column::gutter(window.viewport_size().width))
                    .pt(dock::TOP)
                    .pb(if window.viewport_size().width > theme::PANEL_BREAKPOINT {
                        dock::BOTTOM
                    } else {
                        dock::BOTTOM_NARROW
                    })
                    .children(self.shelf(window, cx))
                    .child(composer::editor_card(
                        "new-thread-editor",
                        Textarea::new(&self.draft_input.entity)
                            .appearance(false)
                            .aria_label("First message")
                            .disabled(busy || first_locked),
                        Bar {
                            pills: vec![
                                self.folder_pill(draft, fold, cx),
                                self.mode_pill(!busy && !first_locked, fold, cx),
                                self.draft_harness_pill(draft, fold, cx),
                            ],
                            limit: None,
                            action: Some(self.start_action(draft, fold.send, cx)),
                            narrow: !fold.reasoning,
                        },
                    )),
            )
    }

    fn recover_first_button(&self, draft: &Draft, cx: &Context<Self>) -> Option<Div> {
        if draft.busy()
            || self.first_draft_locked()
            || !self.first_message().is_empty()
            || self.conversation.drafts.unplaced_first().is_empty()
        {
            return None;
        }
        let button = Button::new("recover-first-message")
            .small()
            .label("Restore earlier draft here")
            .on_click(cx.listener(|this, _, window, cx| this.recover_first_message(window, cx)));
        Some(
            h_flex()
                .px(space::LG)
                .py(space::SM)
                .child(texture_button::adopt(
                    "recover-first-message",
                    button,
                    Tone::Ghost,
                    radius::SM,
                    cx,
                )),
        )
    }

    /// The middle of the screen: where the thread will run and what to do.
    fn start_heading(&self, draft: &Draft, cx: &Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let home = std::env::home_dir();
        let folder = self.new_thread.folder.as_deref();
        let path = folder.map(|folder| new_thread::folder_label(folder, home.as_deref()));
        let name = folder
            .and_then(std::path::Path::file_name)
            .map(|name| name.to_string_lossy().into_owned());
        let error = match &draft.state {
            StartState::FolderFailed(reason) => Some(reason.clone()),
            _ => None,
        };
        let detail = error.clone().unwrap_or_else(|| {
            if path.is_none() && draft.needs_folder() {
                "Choose a working folder below before sending.".into()
            } else {
                "Pick a working folder, permission mode and harness below, then send your first message.".into()
            }
        });
        v_flex()
            .id("new-thread-heading")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .justify_center()
            .items_center()
            .gap(space::SM)
            .p(space::XL)
            .text_align(TextAlign::Center)
            .children(path.map(|path| {
                h_flex()
                    .id("new-thread-folder-badge")
                    .test_support()
                    .gap(overlay::BADGE_GAP)
                    .px(overlay::BADGE_X)
                    .py(space::XS)
                    .rounded(radius::PILL)
                    .bg(palette.surface.sidebar.background)
                    .border_1()
                    .border_color(palette.surface.edge)
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(typography::MICRO.size)
                    .text_color(palette.text.muted)
                    .child(
                        svg()
                            .path("icons/folder.svg")
                            .size(icon::GLYPH)
                            .text_color(palette.text.muted),
                    )
                    .child(path)
            }))
            .child(
                div()
                    .mt(overlay::HEADING_TOP)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(overlay::HEADING)
                    .text_color(palette.text.primary)
                    .child(name.map_or_else(
                        || "Start a new thread".to_owned(),
                        |name| format!("Start a new thread in {name}"),
                    )),
            )
            .child(
                div()
                    .id("new-thread-detail")
                    .test_support()
                    .max_w(overlay::HEADING_DETAIL)
                    .text_size(typography::ROW.size)
                    .text_color(if error.is_some() {
                        cx.theme().danger
                    } else {
                        palette.text.muted.into()
                    })
                    .child(detail),
            )
            .children(self.discovery.message().map(|message| {
                div()
                    .text_size(typography::SMALL.size)
                    .text_color(palette.text.muted)
                    .child(message)
            }))
    }

    /// The working folder trigger; it opens the folder shelf.
    fn folder_pill(&self, draft: &Draft, fold: bar::Fold, cx: &Context<Self>) -> AnyElement {
        let home = std::env::home_dir();
        let folder = self.new_thread.folder.as_deref();
        let name = folder.and_then(std::path::Path::file_name).map_or_else(
            || "Folder".to_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        let path = folder.map(|folder| new_thread::folder_label(folder, home.as_deref()));
        pill(
            Pill {
                id: "choose-folder",
                icon: "icons/folder.svg",
                tint: None,
                label: name.into(),
                detail: None,
                show_label: fold.folder,
                open: self.shown_shelf() == Some(Shelf::Folder),
                enabled: !draft.busy() && !self.first_draft_locked(),
                accessible: path.as_ref().map_or_else(
                    || "Choose working folder".into(),
                    |path| format!("Working folder, {path}"),
                ),
                tooltip: path.map_or_else(
                    || "Choose a working folder · ⌘O adds one".into(),
                    |path| format!("Working folder: {path}"),
                ),
                focus: self.dock.folder_trigger.clone(),
                attention: false,
            },
            cx,
        )
        .map(|pill| {
            pill.on_click(
                cx.listener(|this, _, window, cx| this.toggle_shelf(Shelf::Folder, window, cx)),
            )
        })
        .into_any_element()
    }

    fn start_notice(&self, draft: &Draft, cx: &Context<Self>) -> Option<Div> {
        let notice = match &draft.state {
            StartState::Rejected(notice) => notice,
            _ => match &draft.stop_notice {
                Some(notice) => notice,
                None => {
                    return draft
                        .input_notice
                        .as_deref()
                        .or_else(|| (!draft.busy()).then(|| self.first_draft_notice()).flatten())
                        .map(|notice| input_notice(notice, cx));
                }
            },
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
                    let button = Button::new("show-data-folder")
                        .small()
                        .label("Show data folder")
                        .on_click(|_, _, cx| {
                            if let Ok(path) = crate::data::application_directory() {
                                cx.reveal_path(&path);
                            }
                        });
                    texture_button::adopt("show-data-folder", button, Tone::Ghost, radius::SM, cx)
                })),
        )
    }

    fn start_action(&self, draft: &Draft, label: bool, cx: &Context<Self>) -> AnyElement {
        let button = Button::new("start-new-thread")
            .track_focus(&self.new_thread_submit_focus)
            .flex_none();
        let starting = |button: Button, word: &'static str, id: &'static str| {
            let button = texture_button::texture(button, Tone::Raised, Scale::Regular, cx)
                .child(texture_button::label(word));
            (id, button)
        };
        match &draft.state {
            StartState::Starting {
                prompt: Some(_),
                stop,
                ..
            } => {
                let stopping = stop.active();
                let word = if stopping { "Stopping…" } else { "Stop" };
                let (id, button) = starting(button, word, "stop-opening");
                let button = button
                    .disabled(stopping)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.stop_opening(cx);
                    }));
                let dress =
                    Dress::new(Tone::Raised, Scale::Regular).dimmed(stopping, dock::DISABLED);
                texture_button::press(id, button, dress, cx).into_any_element()
            }
            StartState::Starting { .. } => {
                let (id, button) = starting(button, "Starting…", "starting");
                let dress = Dress::new(Tone::Raised, Scale::Regular).dimmed(true, dock::DISABLED);
                texture_button::press(id, button.disabled(true), dress, cx).into_any_element()
            }
            _ => composer::bar_view::send(
                button,
                label,
                draft.busy() || self.conversation.disconnected || self.first_draft_locked(),
                cx,
            )
            .map(|send| {
                send.tooltip("Send · ↵ · New line · ⇧↵")
                    .on_click(cx.listener(|this, _, window, cx| this.submit_new_thread(window, cx)))
            })
            .into_any_element(),
        }
    }
}

/// Information about the first message's last edit, in the quiet ink: it
/// is not a failure.
fn input_notice(notice: &str, cx: &App) -> Div {
    div()
        .px(space::LG)
        .py(space::SM)
        .bg(cx.theme().muted)
        .text_size(typography::SMALL.size)
        .text_color(cx.theme().muted_foreground)
        .child(notice.to_owned())
}
