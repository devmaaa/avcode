//! The composer's bar: the shelf triggers as raised pills on the left (the
//! permission mode, the harness and model, the agents), Send on the right.
//! Labels fold away on narrow docks (see `dock::bar`); Send never leaves and
//! never shrinks.

use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable as _, Selectable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::surface::press::Press;
use crate::surface::texture_button::{
    self, Dress, Scale, Tone, glyph, label, press, small_glyph, texture,
};
use crate::surface::turned;
use crate::theme::motion;
use crate::theme::scale::{dock, icon};
use crate::theme::tokens::Palette;

/// One shelf trigger.
pub(crate) struct Pill {
    pub(crate) id: &'static str,
    pub(crate) icon: &'static str,
    /// The icon's tint, such as a harness mark's brand colour; the ink
    /// otherwise.
    pub(crate) tint: Option<Rgba>,
    pub(crate) label: SharedString,
    /// A second, quieter word, such as the reasoning level.
    pub(crate) detail: Option<SharedString>,
    /// The label shows; otherwise the icon stands alone.
    pub(crate) show_label: bool,
    pub(crate) open: bool,
    pub(crate) enabled: bool,
    /// What assistive technology hears, label or not.
    pub(crate) accessible: String,
    pub(crate) tooltip: String,
    pub(crate) focus: FocusHandle,
    /// Something behind the trigger needs the person: the attention dot,
    /// which the accessible name also says in words.
    pub(crate) attention: bool,
}

/// A raised pill: icon, label, a hairline and the quieter detail, and the
/// chevron that turns up while its shelf is open. Folded, the icon stands
/// alone in a square button; its tooltip and name still say what it opens.
pub(crate) fn pill(pill: Pill, cx: &App) -> Press<Button> {
    let dress = Dress::new(Tone::Raised, Scale::Regular)
        .open(pill.open)
        .dimmed(!pill.enabled, dock::DISABLED);
    let id = pill.id;
    press(id, pill_button(pill, cx), dress, cx)
}

fn pill_button(pill: Pill, cx: &App) -> Button {
    let palette = Palette::of(cx);
    let ink = palette.text.primary;
    let mark = pill.tint.unwrap_or(ink);
    let button = texture(Button::new(pill.id), Tone::Raised, Scale::Regular, cx)
        .track_focus(&pill.focus)
        .selected(pill.open)
        .disabled(!pill.enabled)
        .when(!pill.enabled, |button| button.opacity(dock::DISABLED))
        .accessibility_label(pill.accessible)
        .tooltip(pill.tooltip);
    if !pill.show_label {
        return texture_button::square(button, Tone::Raised, Scale::Regular, cx)
            .flex_none()
            .child(glyph(pill.icon, mark));
    }
    button
        .min_w_0()
        .flex_shrink(1.)
        .pl(dock::PILL_PAD_LEFT)
        .child(
            h_flex()
                .min_w_0()
                .items_center()
                .gap(dock::PILL_GAP)
                .child(glyph(pill.icon, mark))
                .child(label(pill.label).flex_shrink(1.))
                .when(pill.attention, |row| {
                    row.child(crate::surface::attention_dot(cx))
                })
                .when_some(pill.detail, |row, detail| {
                    row.child(
                        div()
                            .flex_none()
                            .w(dock::DIVIDER_WIDTH)
                            .h(dock::DIVIDER)
                            .mx(dock::DIVIDER_WIDTH)
                            .bg(palette.surface.edge),
                    )
                    .child(
                        label(detail)
                            .flex_none()
                            .font_weight(FontWeight(450.))
                            .text_color(palette.text.muted),
                    )
                })
                // The chevron turns over while the shelf is open.
                .child(turned(
                    "chevron",
                    small_glyph("icons/chevron-down.svg", ink),
                    (pill.open, 0.5),
                    motion::TURN,
                )),
        )
}

/// Send keeps its arrow; its word folds away on the narrowest docks.
pub(crate) fn send(button: Button, show_label: bool, disabled: bool, cx: &App) -> Press<Button> {
    let dress = Dress::new(Tone::Primary, Scale::Regular).dimmed(disabled, dock::DISABLED);
    press(
        "send-face",
        send_button(button, show_label, disabled, cx),
        dress,
        cx,
    )
}

fn send_button(button: Button, show_label: bool, disabled: bool, cx: &App) -> Button {
    let ink = Palette::of(cx).text.on_accent;
    let button = texture(button, Tone::Primary, Scale::Regular, cx)
        .flex_none()
        .accessibility_label("Send")
        .disabled(disabled)
        .when(disabled, |button| button.opacity(dock::DISABLED));
    if show_label {
        button
            .pl(dock::SEND_PAD_LEFT)
            .pr(dock::SEND_PAD_RIGHT)
            .child(
                h_flex()
                    .items_center()
                    .gap(dock::PILL_GAP)
                    .child(label("Send"))
                    .child(glyph("icons/arrow-up.svg", ink).size(icon::XS)),
            )
    } else {
        texture_button::square(button, Tone::Primary, Scale::Regular, cx)
            .child(glyph("icons/arrow-up.svg", ink))
    }
}
