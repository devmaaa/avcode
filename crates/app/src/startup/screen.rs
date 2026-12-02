//! The startup window: the same brand row as the title row, then the
//! database message in a texture card, so a failed start still looks like
//! avcode.

use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Failed, Failure, StartupView, State};
use crate::assets;
use crate::surface::texture_button::{Tone, adopt};
use crate::surface::{TextureCard, card_description, card_footer, card_header, etched_separator};
use crate::theme::scale::{border, control, icon, radius, space, typography};
use crate::theme::tokens::{Palette, StateKind};
use crate::title_row::layout::{self, FULLSCREEN_LEFT_INSET, TRAFFIC_LIGHT_INSET};

/// The widest the startup message grows, so its lines stay readable.
const MESSAGE_WIDTH: Pixels = px(460.);

impl Failure {
    /// How serious the failure is: a lock or a newer database waits on the
    /// person; damage or a missing folder is a failure.
    fn state(self) -> StateKind {
        match self {
            Self::AlreadyOpen
            | Self::Locked
            | Self::Newer
            | Self::DiskFull { .. }
            | Self::UpgradeCopyConflict => StateKind::Attention,
            Self::Damaged | Self::Unavailable => StateKind::Failure,
        }
    }
}

impl StartupView {
    fn failure(&self, failure: &Failed, cx: &Context<Self>) -> impl IntoElement {
        let (title, detail) = failure.reason.words();
        let palette = Palette::of(cx);
        let state = failure.reason.state();
        div()
            .id("database-startup-failure")
            .test_support()
            .role(Role::Alert)
            .aria_label(title)
            .w_full()
            .max_w(MESSAGE_WIDTH)
            .child(
                TextureCard::raised()
                    .rounded(radius::LG)
                    .child(
                        card_header()
                            .pt(space::LG)
                            .gap(space::XS)
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(space::SM)
                                    .child(
                                        svg()
                                            .path(match state {
                                                StateKind::Failure => "icons/circle-x.svg",
                                                _ => "icons/triangle-alert.svg",
                                            })
                                            .size(icon::SM)
                                            .flex_none()
                                            .text_color(palette.state.tone(state).mark),
                                    )
                                    .child(
                                        div()
                                            .text_size(typography::HEADING.size)
                                            .line_height(typography::HEADING.line_height)
                                            .font_weight(typography::HEADING.weight)
                                            .text_color(palette.text.primary)
                                            .child(title),
                                    ),
                            )
                            .child(
                                card_description(detail, cx)
                                    .pl(icon::SM + space::SM)
                                    .pb(space::XS)
                                    .whitespace_normal(),
                            )
                            .when_some(failure.copy_detail(), |header, copy| {
                                header.child(
                                    card_description(copy, cx)
                                        .pl(icon::SM + space::SM)
                                        .pb(space::XS)
                                        .whitespace_normal(),
                                )
                            }),
                    )
                    .child(etched_separator(cx))
                    .child(self.actions(cx)),
            )
    }

    fn actions(&self, cx: &Context<Self>) -> Div {
        card_footer()
            .child(adopt(
                "startup-quit",
                Button::new("startup-quit")
                    .label("Quit")
                    .on_click(|_, _, cx| cx.quit()),
                Tone::Ghost,
                radius::SM,
                cx,
            ))
            .child(
                h_flex()
                    .gap(space::SM)
                    .when_some(self.directory.clone(), |row, directory| {
                        let button = Button::new("startup-data-folder")
                            .label("Open data folder")
                            .on_click(move |_, _, cx| {
                                if let Some(folder) =
                                    directory.ancestors().find(|path| path.is_dir())
                                {
                                    cx.open_with_system(folder);
                                }
                            });
                        row.child(adopt(
                            "startup-data-folder",
                            button,
                            Tone::Raised,
                            radius::SM,
                            cx,
                        ))
                    })
                    .child(adopt(
                        "startup-retry",
                        Button::new("startup-retry")
                            .label("Try again")
                            .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
                        Tone::Primary,
                        radius::SM,
                        cx,
                    )),
            )
    }
}

impl Render for StartupView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let content = match &self.state {
            State::Ready(view) => return view.clone().into_any_element(),
            State::Opening(upgrading) => v_flex()
                .gap(space::XS)
                .items_center()
                .max_w(MESSAGE_WIDTH)
                .text_size(typography::LABEL.size)
                .line_height(typography::LABEL.line_height)
                .text_color(palette.text.muted)
                .child(if upgrading.is_some() {
                    "Upgrading saved threads…"
                } else {
                    "Opening threads…"
                })
                .when_some(
                    upgrading.as_ref().and_then(|upgrade| upgrade.copy.as_ref()),
                    |line, path| {
                        line.child("Previous store copy location").child(
                            div()
                                .w_full()
                                .whitespace_normal()
                                .child(path.display().to_string()),
                        )
                    },
                )
                .into_any_element(),
            State::Failed(failure) => self.failure(failure, cx).into_any_element(),
        };
        v_flex()
            .size_full()
            .bg(palette.surface.window.background)
            .text_color(palette.text.primary)
            .text_size(typography::BODY.size)
            .line_height(typography::BODY.line_height)
            .font_family(cx.theme().font_family.clone())
            .child(startup_title(window, cx))
            .child(
                v_flex()
                    .flex_1()
                    .justify_center()
                    .items_center()
                    .px(space::XL)
                    .pb(control::TITLE_ROW)
                    .child(content),
            )
            .into_any_element()
    }
}

/// The brand half of the title row: mark and name where the app's title row
/// has them, on the window's ground, with the same hairline below.
fn startup_title(window: &Window, cx: &App) -> impl IntoElement {
    let palette = Palette::of(cx);
    let inset = if cfg!(target_os = "macos") && !window.is_fullscreen() {
        TRAFFIC_LIGHT_INSET
    } else {
        FULLSCREEN_LEFT_INSET
    };
    h_flex()
        .id("startup-title")
        .h(control::TITLE_ROW)
        .flex_none()
        .items_center()
        .pl(inset + control::ICON_BUTTON + space::XS * 2.)
        .gap(layout::BRAND_GAP)
        .border_b(border::hairline(window.scale_factor()))
        .border_color(palette.surface.divider)
        .window_control_area(WindowControlArea::Drag)
        .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
        .child(
            svg()
                .path(assets::MARK)
                .w(layout::BRAND_MARK_WIDTH)
                .h(layout::BRAND_MARK_HEIGHT)
                .flex_none()
                .text_color(palette.text.primary),
        )
        .child(
            div()
                .text_size(typography::LABEL.size)
                .line_height(typography::LABEL.line_height)
                .font_weight(FontWeight::SEMIBOLD)
                .child(layout::BRAND_WORD),
        )
}
