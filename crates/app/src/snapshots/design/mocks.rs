//! Gallery mocks built only from the primitives: the texture card anatomy, a
//! tool card, a permission card and dense sidebar rows.

use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::foundation::heading;
use crate::surface::texture_button::{self, Tone};
use crate::surface::{
    IconButton, StatusPill, TextureCard, card_content, card_description, card_footer, card_header,
    card_title, etched_separator,
};
use crate::theme::scale::{border, concentric_radius, control, icon, radius, space, typography};
use crate::theme::tokens::{Palette, StateKind, SurfaceRole};

pub(super) fn texture_card(cx: &App) -> Div {
    let palette = Palette::of(cx);
    v_flex().gap(space::SM).child(heading("Texture card: header, content, footer", cx)).child(
        TextureCard::raised()
            .child(
                card_header().child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .child(
                            v_flex()
                                .gap(space::XXS)
                                .child(card_title("Layered surface", cx))
                                .child(card_description(
                                    "Outer hairline, inner highlight, nested radii",
                                    cx,
                                )),
                        )
                        .child(StatusPill::new(StateKind::Success, "Ready")),
                ),
            )
            .child(etched_separator(cx))
            .child(
                card_content().child(
                    TextureCard::sunken()
                        .rounded(concentric_radius(radius::LG, space::LG))
                        .child(
                            div()
                                .px(space::MD)
                                .py(space::SM)
                                .text_size(typography::SMALL.size)
                                .text_color(palette.text.secondary)
                                .child("A sunken well inside: its radius is the card's minus the padding."),
                        ),
                ),
            )
            .child(etched_separator(cx))
            .child(
                card_footer()
                    .child(
                        div()
                            .text_size(typography::SMALL.size)
                            .text_color(palette.text.muted)
                            .child("Etched separator above"),
                    )
                    .child(
                        h_flex()
                            .gap(space::XXS)
                            .child(IconButton::new("card-copy", "icons/copy.svg", "Copy").compact())
                            .child(IconButton::new("card-more", "icons/ellipsis.svg", "More").compact()),
                    ),
            ),
    )
}

fn code_well(text: &'static str, outer: Pixels, inset: Pixels, cx: &App) -> TextureCard {
    let palette = Palette::of(cx);
    TextureCard::sunken()
        .rounded(concentric_radius(outer, inset))
        .flat()
        .child(
            div()
                .px(space::SM)
                .py(space::XS)
                .truncate()
                .font_family(cx.theme().mono_font_family.clone())
                .text_size(typography::CODE.size)
                .line_height(typography::CODE.line_height)
                .text_color(palette.text.secondary)
                .child(text),
        )
}

pub(super) fn tool_card(cx: &App) -> Div {
    let palette = Palette::of(cx);
    v_flex()
        .gap(space::SM)
        .child(heading("Mock: tool card", cx))
        .child(
            TextureCard::raised()
                .rounded(radius::MD)
                .child(
                    h_flex()
                        .h(control::BUTTON_MD)
                        .px(space::MD)
                        .gap(space::SM)
                        .items_center()
                        .child(
                            svg()
                                .path("icons/square-terminal.svg")
                                .size(icon::XS)
                                .flex_none()
                                .text_color(palette.text.muted),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(typography::LABEL.size)
                                .font_weight(FontWeight::MEDIUM)
                                .child("cargo test -p avcode-engine"),
                        )
                        .child(StatusPill::new(StateKind::Working, "Running"))
                        .child(
                            IconButton::new("tool-copy", "icons/copy.svg", "Copy output").compact(),
                        ),
                )
                .child(etched_separator(cx))
                .child(div().p(space::SM).child(code_well(
                    "test result: ok. 72 passed; 0 failed; finished in 0.04s",
                    radius::MD,
                    space::SM,
                    cx,
                ))),
        )
}

pub(super) fn permission_card(cx: &App) -> Div {
    let palette = Palette::of(cx);
    v_flex()
        .gap(space::SM)
        .child(heading("Mock: permission card", cx))
        .child(
            TextureCard::raised()
                .rounded(radius::MD)
                .state_border(StateKind::Attention)
                .child(
                    h_flex()
                        .h(control::BUTTON_MD)
                        .px(space::MD)
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_size(typography::LABEL.size)
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Run a command?"),
                        )
                        .child(
                            StatusPill::new(StateKind::Attention, "Needs you")
                                .icon(StatusPill::default_icon(StateKind::Attention)),
                        ),
                )
                .child(etched_separator(cx))
                .child(
                    v_flex()
                        .p(space::SM)
                        .gap(space::SM)
                        .child(code_well(
                            "printf '%s\\n' '- Keep cache local.' > review-notes.md",
                            radius::MD,
                            space::SM,
                            cx,
                        ))
                        .child(
                            h_flex()
                                .gap(space::SM)
                                .child(texture_button::adopt(
                                    "allow-once",
                                    Button::new("allow-once").small().label("Allow once"),
                                    Tone::Primary,
                                    radius::SM,
                                    cx,
                                ))
                                .child(texture_button::adopt(
                                    "allow-thread",
                                    Button::new("allow-thread")
                                        .small()
                                        .label("Allow for thread"),
                                    Tone::Raised,
                                    radius::SM,
                                    cx,
                                ))
                                .child(div().flex_1())
                                .child(
                                    div()
                                        .text_size(typography::SMALL.size)
                                        .text_color(palette.text.muted)
                                        .child("Esc to reject"),
                                ),
                        ),
                ),
        )
}

/// One dense sidebar row: an optional state mark, the title on one line and
/// the time at the right.
fn sidebar_row(
    mark: Option<StateKind>,
    title: &'static str,
    time: &'static str,
    selected: bool,
    hairline: Pixels,
    cx: &App,
) -> Div {
    let palette = Palette::of(cx);
    h_flex()
        .h(control::LIST_ROW)
        .px(space::SM)
        .gap(space::SM)
        .items_center()
        .rounded(radius::SM)
        .when(selected, |row| {
            row.bg(palette.control.selected)
                .border(hairline)
                .border_color(palette.control.selected_border)
        })
        .child(
            div()
                .size(icon::XS)
                .flex_none()
                .when_some(mark, |slot, kind| {
                    slot.child(
                        svg()
                            .path(StatusPill::default_icon(kind))
                            .size(icon::XS)
                            .text_color(palette.state.tone(kind).mark),
                    )
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(typography::LABEL.size)
                .line_height(typography::LABEL.line_height)
                .font_weight(if selected {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if selected {
                    palette.text.primary
                } else {
                    palette.text.secondary
                })
                .child(title),
        )
        .child(
            div()
                .flex_none()
                .text_size(typography::SMALL.size)
                .text_color(palette.text.muted)
                .child(time),
        )
}

pub(super) fn sidebar_rows(window: &Window, cx: &App) -> Div {
    let palette = Palette::of(cx);
    let hairline = border::hairline(window.scale_factor());
    let rows = [
        (
            Some(StateKind::Working),
            "Review weekly reports and totals",
            "now",
            true,
        ),
        (
            Some(StateKind::Attention),
            "Check permissions on replay fixtures",
            "2m",
            false,
        ),
        (None, "Summarise the incident timeline", "1h", false),
        (
            Some(StateKind::Failure),
            "Migrate the settings file format",
            "3h",
            false,
        ),
        (None, "Draft the release notes", "1d", false),
    ];
    v_flex()
        .gap(space::SM)
        .child(heading("Mock: dense sidebar rows", cx))
        .child(
            TextureCard::new(SurfaceRole::Sidebar)
                .rounded(radius::MD)
                .flat()
                .child(
                    v_flex()
                        .p(space::XS)
                        .gap(space::XXS)
                        .child(
                            h_flex()
                                .h(control::LIST_ROW)
                                .px(space::SM)
                                .gap(space::SM)
                                .items_center()
                                .text_size(typography::SMALL.size)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(palette.text.muted)
                                .child(
                                    svg()
                                        .path("icons/folder.svg")
                                        .size(icon::XS)
                                        .text_color(palette.text.muted),
                                )
                                .child("weekly-reports"),
                        )
                        .children(rows.into_iter().map(|(mark, title, time, selected)| {
                            sidebar_row(mark, title, time, selected, hairline, cx)
                        })),
                ),
        )
}
