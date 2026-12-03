//! Gallery sections for the foundation: surfaces, type, states and buttons.

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::surface::{IconButton, IconButtonState, StatusPill, TextureCard};
use crate::theme::scale::{border, concentric_radius, icon, radius, space, typography};
use crate::theme::tokens::{Palette, StateKind, SurfaceRole};

/// Height of a surface swatch in the gallery.
const SWATCH: Pixels = px(56.);
/// Width of the pill column in the state legend.
const PILL_COLUMN: Pixels = px(132.);

pub(super) fn heading(label: &'static str, cx: &App) -> Div {
    let palette = Palette::of(cx);
    div()
        .text_size(typography::SMALL.size)
        .line_height(typography::SMALL.line_height)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.text.muted)
        .child(label)
}

pub(super) fn surfaces(window: &Window, cx: &App) -> Div {
    let palette = Palette::of(cx);
    let hairline = border::hairline(window.scale_factor());
    let layers = [
        ("Window", "base", SurfaceRole::Window),
        ("Sidebar", "rail", SurfaceRole::Sidebar),
        ("Raised", "card", SurfaceRole::Raised),
        ("Sunken", "code, terminal", SurfaceRole::Sunken),
        ("Overlay", "menus, switcher", SurfaceRole::Overlay),
    ];
    v_flex()
        .gap(space::SM)
        .child(heading("Surfaces", cx))
        .child(
            h_flex()
                .gap(space::SM)
                .children(layers.into_iter().map(|(name, use_, role)| {
                    let layer = palette.surface.layer(role);
                    div()
                        .flex_1()
                        .min_w_0()
                        .rounded(radius::MD)
                        .border(hairline)
                        .border_color(layer.border_outer)
                        .child(
                            v_flex()
                                .h(SWATCH)
                                .rounded(concentric_radius(radius::MD, hairline))
                                .border(hairline)
                                .border_color(layer.border_inner)
                                .bg(layer.background)
                                .px(space::SM)
                                .py(space::XS)
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(typography::SMALL.size)
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(name),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(typography::SMALL.size)
                                        .text_color(palette.text.muted)
                                        .child(use_),
                                ),
                        )
                })),
        )
}

pub(super) fn type_scale(cx: &App) -> Div {
    let palette = Palette::of(cx);
    let rows = [
        (
            "Title 18/24 semibold",
            typography::TITLE,
            palette.text.primary,
            false,
        ),
        (
            "Heading 15/21 semibold",
            typography::HEADING,
            palette.text.primary,
            false,
        ),
        (
            "Body 14/21 — the conversation reads at this size",
            typography::BODY,
            palette.text.primary,
            false,
        ),
        (
            "Label 13/18 — controls, rows, the title row",
            typography::LABEL,
            palette.text.secondary,
            false,
        ),
        (
            "Small 12/17 — times, counts, captions",
            typography::SMALL,
            palette.text.muted,
            false,
        ),
        (
            "Code 12.5/19 — cargo test -p avcode",
            typography::CODE,
            palette.text.primary,
            true,
        ),
    ];
    v_flex()
        .gap(space::SM)
        .child(heading("Type and text", cx))
        .child(
            TextureCard::raised().rounded(radius::MD).child(
                v_flex()
                    .px(space::MD)
                    .py(space::SM)
                    .gap(space::XS)
                    .children(rows.into_iter().map(|(sample, style, color, mono)| {
                        div()
                            .truncate()
                            .text_size(style.size)
                            .line_height(style.line_height)
                            .font_weight(style.weight)
                            .text_color(color)
                            .when(mono, |row| {
                                row.font_family(cx.theme().mono_font_family.clone())
                            })
                            .child(sample)
                    }))
                    .child(text_roles(palette)),
            ),
        )
}

fn text_roles(palette: &Palette) -> Div {
    h_flex()
        .pt(space::XS)
        .gap(space::MD)
        .items_center()
        .text_size(typography::SMALL.size)
        .child(div().text_color(palette.text.link).child("Link"))
        .child(div().text_color(palette.text.disabled).child("Disabled"))
        .child(
            div()
                .px(space::SM)
                .rounded(radius::SM)
                .bg(palette.accent.fill)
                .text_color(palette.text.on_accent)
                .font_weight(FontWeight::MEDIUM)
                .child("On accent"),
        )
        .child(
            div()
                .px(space::XS)
                .bg(palette.accent.selection)
                .child("Selected text"),
        )
}

pub(super) fn states(cx: &App) -> Div {
    let palette = Palette::of(cx);
    let rows = [
        (StateKind::Working, "Working", "a turn or tool is running"),
        (
            StateKind::Attention,
            "Needs you",
            "a permission or question waits",
        ),
        (StateKind::Success, "Done", "the turn or check finished"),
        (StateKind::Failure, "Failed", "the turn or command failed"),
        (StateKind::Neutral, "Idle", "nothing is happening"),
    ];
    v_flex()
        .gap(space::SM)
        .child(heading("States: mark, pill, meaning", cx))
        .child(
            TextureCard::raised().rounded(radius::MD).child(
                v_flex()
                    .px(space::MD)
                    .py(space::SM)
                    .gap(space::XS)
                    .children(rows.into_iter().map(|(kind, label, meaning)| {
                        let tone = palette.state.tone(kind);
                        h_flex()
                            .gap(space::MD)
                            .items_center()
                            .child(
                                svg()
                                    .path(StatusPill::default_icon(kind))
                                    .size(icon::SM)
                                    .flex_none()
                                    .text_color(tone.mark),
                            )
                            .child(div().w(PILL_COLUMN).flex_none().child(
                                StatusPill::new(kind, label).icon(StatusPill::default_icon(kind)),
                            ))
                            .child(
                                div()
                                    .text_size(typography::SMALL.size)
                                    .text_color(palette.text.secondary)
                                    .child(meaning),
                            )
                    })),
            ),
        )
}

pub(super) fn buttons(cx: &App) -> Div {
    let palette = Palette::of(cx);
    let states = [
        ("Rest", IconButtonState::Default),
        ("Hover", IconButtonState::Hover),
        ("Pressed", IconButtonState::Pressed),
        ("On", IconButtonState::Selected),
        ("Focus", IconButtonState::Focused),
        ("Disabled", IconButtonState::Disabled),
    ];
    v_flex()
        .gap(space::SM)
        .child(heading("Icon button, 28 point hit area", cx))
        .child(
            TextureCard::raised().rounded(radius::MD).child(
                h_flex()
                    .px(space::MD)
                    .py(space::SM)
                    .justify_between()
                    .children(
                        states
                            .into_iter()
                            .enumerate()
                            .map(|(index, (label, state))| {
                                v_flex()
                                    .items_center()
                                    .gap(space::XS)
                                    .child(
                                        IconButton::new(
                                            ("gallery-button", index),
                                            "icons/panel-right.svg",
                                            label,
                                        )
                                        .preview_state(state),
                                    )
                                    .child(
                                        div()
                                            .text_size(typography::SMALL.size)
                                            .text_color(palette.text.muted)
                                            .child(label),
                                    )
                            }),
                    ),
            ),
        )
}

/// The Pip Meter at each level, beside the word that names the level.
pub(super) fn pip_meters(cx: &App) -> Div {
    let palette = Palette::of(cx);
    let levels = [
        ("Default", None),
        ("Low", Some(0)),
        ("Medium", Some(1)),
        ("High", Some(2)),
        ("Max", Some(3)),
    ];
    v_flex()
        .gap(space::SM)
        .child(heading("Pip Meter, reasoning level", cx))
        .child(
            TextureCard::raised().rounded(radius::MD).child(
                h_flex()
                    .px(space::MD)
                    .py(space::SM)
                    .justify_between()
                    .children(levels.into_iter().map(|(label, level)| {
                        h_flex()
                            .gap(space::XS)
                            .child(
                                div()
                                    .text_size(typography::SMALL.size)
                                    .text_color(palette.text.secondary)
                                    .child(label),
                            )
                            .child(crate::surface::PipMeter::new(level, 4))
                    })),
            ),
        )
}
