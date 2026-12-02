//! The milled texture button of the design (`.tex-btn`), drawn on the
//! component library's [`Button`] so it keeps its focus, keyboard and
//! accessibility behaviour: a raised gradient with an inner catch-light, the
//! dark primary, and the quiet ghost, in four heights.
//!
//! The library's own fills stay clear; [`press`] paints the design's faces
//! (the hover gradient and shadow, the pressed inset shadow) and fades and
//! sinks them as the prototype does.

use gpui_kit::component::FocusableExt as _;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::*;

use super::press::{Look, Press, looks};
use crate::theme::motion;
use crate::theme::scale::{dock, icon, typography};
use crate::theme::tokens::Palette;

/// How the button stands out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    /// Raised on the surface with a hairline ring (`.tex-btn`).
    Raised,
    /// The one dark action (`.tex-btn.primary`).
    Primary,
    /// No fill until hovered (`.tex-btn.ghost`).
    Ghost,
    /// No fill until hovered, then the failure tint: a refusal
    /// (`.tex-btn.danger-ghost`).
    Danger,
}

/// The button's height and the type inside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scale {
    /// Full-width sidebar action: 31 high, radius 9 (`.full`).
    Wide,
    /// Composer pills and Send: 28 high, radius 8.
    Regular,
    /// Card actions: 25 high, radius 7 (`.sm`).
    Small,
}

impl Scale {
    pub(crate) const fn height(self) -> Pixels {
        match self {
            Self::Wide => px(31.),
            Self::Regular => px(28.),
            Self::Small => px(25.),
        }
    }

    pub(crate) const fn radius(self) -> Pixels {
        match self {
            Self::Wide => px(9.),
            Self::Regular => px(8.),
            Self::Small => px(7.),
        }
    }

    const fn padding(self) -> Pixels {
        match self {
            Self::Wide => px(10.),
            Self::Regular => px(9.),
            Self::Small => px(8.5),
        }
    }

    pub(crate) const fn text(self) -> Pixels {
        match self {
            Self::Wide | Self::Regular => typography::CONTROL.size,
            Self::Small => px(11.5),
        }
    }
}

/// Dress `button` as a texture button: its height, padding, radius and
/// type. The library paints nothing of it: its face is painted by
/// [`press`], which fades it between rest, hover and pressed and sinks it
/// under a press. Content goes in as children made by [`label`] and
/// [`glyph`], so the type is the design's, not the library's.
pub(crate) fn texture(button: Button, tone: Tone, scale: Scale, cx: &App) -> Button {
    let palette = Palette::of(cx);
    let clear = ButtonCustomVariant::new(cx).foreground(rest_ink(tone, palette).into());
    button
        .h(scale.height())
        .px(scale.padding())
        .rounded(scale.radius())
        .text_size(scale.text())
        .font_weight(FontWeight::MEDIUM)
        .custom(clear)
        // The ring takes its width in the layout; the face paints its colour.
        .border_1()
        .border_color(transparent_black())
        .text_color(rest_ink(tone, palette))
}

/// A square icon-only texture button of `scale`'s height.
pub(crate) fn square(button: Button, tone: Tone, scale: Scale, cx: &App) -> Button {
    texture(button, tone, scale, cx)
        .w(scale.height())
        .px_0()
        .justify_center()
}

/// How a texture button is painted: its tone and height, whether its shelf
/// is open (`.module-open`, milled into the bar) and how far it is dimmed
/// while it cannot act.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Dress {
    tone: Tone,
    scale: Scale,
    open: bool,
    dim: Option<f32>,
}

impl Dress {
    #[must_use]
    pub(crate) const fn new(tone: Tone, scale: Scale) -> Self {
        Self {
            tone,
            scale,
            open: false,
            dim: None,
        }
    }

    /// The pill's shelf is open.
    #[must_use]
    pub(crate) const fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// The button cannot act: its face is drawn at `opacity`, flat, and it
    /// does not answer the pointer (`.tex-btn:disabled`).
    #[must_use]
    pub(crate) fn dimmed(mut self, dimmed: bool, opacity: f32) -> Self {
        self.dim = dimmed.then_some(opacity);
        self
    }

    /// The button cannot act now: dimmed to the strength every disabled
    /// control takes.
    #[must_use]
    pub(crate) fn unavailable(self, unavailable: bool) -> Self {
        self.dimmed(unavailable, dock::DISABLED)
    }

    fn look(self, palette: &Palette) -> Look {
        let look = match (self.tone, self.open) {
            (_, true) => looks::opened(palette),
            (Tone::Raised, false) => looks::raised(palette),
            (Tone::Primary, false) => looks::primary(palette),
            (Tone::Ghost, false) => looks::ghost(palette),
            (Tone::Danger, false) => looks::danger(palette),
        };
        match self.dim {
            Some(opacity) => look.dimmed(opacity),
            None => look,
        }
    }
}

/// Paint `button` (dressed by [`texture`] or [`square`]) as `dress` says:
/// its face fades over [`motion::CONTROL`] and sinks under a press over
/// [`motion::PRESS`], and its words take the face's ink.
pub(crate) fn press(
    id: impl Into<ElementId>,
    button: Button,
    dress: Dress,
    cx: &App,
) -> Press<Button> {
    let palette = Palette::of(cx);
    let press = Press::new(id, button, dress.look(palette), motion::CONTROL)
        .rounded(dress.scale.radius())
        .disabled(dress.dim.is_some());
    worn(press, cx)
}

/// A library button on a press: its words take the face's ink as it fades,
/// and its focus ring shows for keyboard focus only.
fn worn(press: Press<Button>, cx: &App) -> Press<Button> {
    let clear = ButtonCustomVariant::new(cx);
    keyboard_ring(press.apply(move |button, mixed| match mixed.ink {
        Some(ink) => button.custom(clear.foreground(ink)).text_color(ink),
        None => button,
    }))
}

/// A library button on a press shows its focus ring for keyboard focus
/// only, never after a pointer click: for a quiet button whose words keep
/// their own colour.
pub(crate) fn keyboard_ring(press: Press<Button>) -> Press<Button> {
    press.keyboard_ring(|button, keyboard| button.focus_ring(keyboard))
}

/// A library button with no fill of its own in any state, its words in
/// the muted ink, ready for [`quiet`].
pub(crate) fn clear(button: Button, cx: &App) -> Button {
    let ink = Palette::of(cx).text.muted;
    button
        .custom(ButtonCustomVariant::new(cx).foreground(ink.into()))
        .text_color(ink)
}

/// A quiet control (`.tex-btn.ghost`) of any shape: no fill until hovered,
/// the selected fill while `selected`, sinking under a press. `control`
/// draws no fill of its own (a library button made [`clear`], a bare
/// element); its glyphs follow the ink through `press::inked`.
pub(crate) fn quiet<E: IntoElement + 'static>(
    id: impl Into<ElementId>,
    control: E,
    radius: Pixels,
    selected: bool,
    cx: &App,
) -> Press<E> {
    let palette = Palette::of(cx);
    let look = if selected {
        looks::chosen(palette)
    } else {
        looks::ghost(palette)
    };
    Press::new(id, control, look, motion::CONTROL).rounded(radius)
}

/// A quiet library button whose words take the ink as it fades.
pub(crate) fn quiet_button(
    id: impl Into<ElementId>,
    button: Button,
    radius: Pixels,
    selected: bool,
    cx: &App,
) -> Press<Button> {
    worn(quiet(id, button, radius, selected, cx), cx)
}

/// A library button of its own size and shape (a small link-like action,
/// an empty state's action) drawn with the texture face of `tone`: its
/// own fills cleared, the face painted at `radius`, fading and sinking as
/// every texture button does.
pub(crate) fn adopt(
    id: impl Into<ElementId>,
    button: Button,
    tone: Tone,
    radius: Pixels,
    cx: &App,
) -> Press<Button> {
    adopt_dressed(id, button, Dress::new(tone, Scale::Regular), radius, cx)
}

/// [`adopt`] in a dress: a button that cannot act now is drawn dimmed, as
/// [`Dress::dimmed`] says, and does not answer the pointer. The dress's
/// height is not used; the button keeps its own.
pub(crate) fn adopt_dressed(
    id: impl Into<ElementId>,
    button: Button,
    dress: Dress,
    radius: Pixels,
    cx: &App,
) -> Press<Button> {
    let look = dress.look(Palette::of(cx));
    adopt_look(id, button, look, motion::CONTROL, radius, cx).disabled(dress.dim.is_some())
}

/// A library button drawn on any `look` that fades over `fade`: a
/// disclosure line in the conversation, a result in a list. Its own fills
/// are cleared and its words rest in the look's ink.
pub(crate) fn adopt_look(
    id: impl Into<ElementId>,
    button: Button,
    look: Look,
    fade: std::time::Duration,
    radius: Pixels,
    cx: &App,
) -> Press<Button> {
    let clear = ButtonCustomVariant::new(cx);
    let button = match look.rest.ink {
        Some(ink) => button.custom(clear.foreground(ink)).text_color(ink),
        None => button.custom(clear),
    };
    let press = Press::new(id, button.rounded(radius), look, fade).rounded(radius);
    worn(press, cx)
}

/// A link-like action (`Show call`, `Show more`): its words in the link
/// ink, the quiet hover fill under the pointer, the press of every quiet
/// button.
pub(crate) fn link(
    id: impl Into<ElementId>,
    button: Button,
    radius: Pixels,
    cx: &App,
) -> Press<Button> {
    let palette = Palette::of(cx);
    let look = looks::quiet(palette, palette.text.link);
    adopt_look(id, button, look, motion::CONTROL, radius, cx)
}

fn rest_ink(tone: Tone, palette: &Palette) -> Rgba {
    match tone {
        Tone::Raised => palette.text.primary,
        Tone::Primary => palette.text.on_accent,
        Tone::Ghost | Tone::Danger => palette.text.muted,
    }
}

/// The button's words, in the button's type.
pub(crate) fn label(text: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .truncate()
        .line_height(relative(1.))
        .child(text.into())
}

/// An icon inside a texture button (14px). GPUI paints an svg only in its
/// own colour, so the caller names it.
pub(crate) fn glyph(path: &'static str, color: impl Into<Hsla>) -> Svg {
    svg()
        .path(path)
        .size(icon::XS)
        .flex_none()
        .text_color(color.into())
}

/// A smaller icon: chevrons and the close mark (`.ic.xs`).
pub(crate) fn small_glyph(path: &'static str, color: impl Into<Hsla>) -> Svg {
    glyph(path, color).size(icon::GLYPH)
}
