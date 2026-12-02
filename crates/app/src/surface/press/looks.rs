//! The looks of avcode's controls, from the palette: the prototype's
//! texture button variants (`.tex-btn`, `.primary`, `.ghost`,
//! `.module-open`, `.danger-ghost`) and its rows.

use gpui_kit::{Hsla, Rgba};

use super::{Face, Look};
use crate::theme::motion;
use crate::theme::scale::border;
use crate::theme::tokens::{Palette, shadow};

/// The raised button: the button gradient on a hairline ring, the hover
/// gradient and a deeper shadow under the pointer, the inset shadow when
/// pressed (`--shadow-btn`, `-hover`, `-active`).
#[must_use]
pub(crate) fn raised(palette: &Palette) -> Look {
    let dark = palette.dark;
    let rest = Face::gradient(palette.button.top, palette.button.bottom)
        .ring(palette.surface.edge)
        .shadow(shadow::button(dark, false))
        .ink(palette.text.primary);
    Look::new(rest, raised_hover(palette), motion::PRESS_SINK)
        .pressed(raised_hover(palette).shadow(shadow::button_pressed(dark)))
        .ring(border::STANDARD)
}

fn raised_hover(palette: &Palette) -> Face {
    Face::gradient(palette.button.hover_top, palette.button.hover_bottom)
        .ring(palette.surface.edge_strong)
        .shadow(shadow::button(palette.dark, true))
        .ink(palette.text.primary)
}

/// The dark primary: brighter by 6% under the pointer (`brightness(1.06)`).
/// GPUI has no filter, so the fill and ring are brightened; the words stay.
#[must_use]
pub(crate) fn primary(palette: &Palette) -> Look {
    let dark = palette.dark;
    let face = |lift: f32| {
        Face::gradient(
            brighten(palette.button.primary_top, lift),
            brighten(palette.button.primary_bottom, lift),
        )
        .ring(brighten(palette.button.primary_border, lift))
        .ink(palette.text.on_accent)
    };
    // The prototype's hover rule for every texture button also gives the
    // primary the raised hover shadow, with its white catch-light.
    Look::new(
        face(1.).shadow(shadow::primary(dark)),
        face(HOVER_LIFT).shadow(shadow::button(dark, true)),
        motion::PRESS_SINK,
    )
    .pressed(face(HOVER_LIFT).shadow(shadow::button_pressed(dark)))
    .ring(border::STANDARD)
}

/// How much brighter the primary is under the pointer.
const HOVER_LIFT: f32 = 1.06;

/// The quiet button: no fill until hovered, then the hover fill and ink.
#[must_use]
pub(crate) fn ghost(palette: &Palette) -> Look {
    quiet(palette, palette.text.muted)
}

/// A quiet button whose words and glyphs rest in `ink`.
#[must_use]
pub(crate) fn quiet(palette: &Palette, ink: Rgba) -> Look {
    let hover = Face::fill(palette.control.hover).ink(palette.text.primary);
    Look::new(Face::clear().ink(ink), hover.clone(), motion::PRESS_SINK)
        .pressed(hover.shadow(shadow::button_pressed(palette.dark)))
}

/// A quiet toggle that is on: the selected fill and its ring in every
/// state, the inset shadow when pressed.
#[must_use]
pub(crate) fn chosen(palette: &Palette) -> Look {
    let face = Face::fill(palette.control.selected)
        .ring(palette.control.selected_border)
        .ink(palette.text.primary);
    Look::held(face.clone(), motion::PRESS_SINK)
        .pressed(face.shadow(shadow::button_pressed(palette.dark)))
        .ring(border::STANDARD)
}

/// A quiet button that warns: the failure tint under the pointer.
#[must_use]
pub(crate) fn danger(palette: &Palette) -> Look {
    let failure = &palette.state.failure;
    let hover = Face::fill(failure.background).ink(failure.foreground);
    Look::new(
        Face::clear().ink(palette.text.muted),
        hover.clone(),
        motion::PRESS_SINK,
    )
    .pressed(hover.shadow(shadow::button_pressed(palette.dark)))
}

/// A pill whose shelf is open (`.module-open`): milled into the bar. The
/// prototype's hover rule outranks it, so under the pointer it rises to
/// the raised hover face.
#[must_use]
pub(crate) fn opened(palette: &Palette) -> Look {
    let rest = Face::fill(palette.surface.sunken.background)
        .ring(palette.surface.edge_strong)
        .shadow(shadow::sunken(palette.dark))
        .ink(palette.text.primary);
    Look::new(rest, raised_hover(palette), motion::PRESS_SINK)
        .pressed(raised_hover(palette).shadow(shadow::button_pressed(palette.dark)))
        .ring(border::STANDARD)
}

/// A row: no fill at rest, the hover fill under the pointer, its words
/// going from `ink` to the primary ink. It sinks a little when pressed.
#[must_use]
pub(crate) fn row(palette: &Palette, ink: Rgba) -> Look {
    Look::new(
        Face::clear().ink(ink),
        Face::fill(palette.control.hover).ink(palette.text.primary),
        motion::ROW_SINK,
    )
}

/// A row held in one fill (the Recessed Latch, a chosen shelf row): it
/// keeps its look under the pointer, as the prototype's selected rows do,
/// and still sinks when pressed.
#[must_use]
pub(crate) fn held(fill: impl Into<Hsla>, shadow: Vec<gpui_kit::BoxShadow>, ink: Rgba) -> Look {
    Look::held(Face::fill(fill).shadow(shadow).ink(ink), motion::ROW_SINK)
}

/// A row in a list of choices (a shelf row, a tab, a navigator row): held
/// in `fill` with `shadow` while it is chosen or under the keyboard
/// highlight, otherwise the hover fill; its words go from `ink` to the
/// primary ink under the pointer.
#[must_use]
pub(crate) fn listed(
    palette: &Palette,
    fill: Option<Rgba>,
    shadow: Vec<gpui_kit::BoxShadow>,
    ink: Rgba,
) -> Look {
    match fill {
        Some(fill) => held(fill, shadow, ink),
        None => row(palette, ink),
    }
}

/// The Recessed Latch: the selected thread row, milled into the sidebar.
#[must_use]
pub(crate) fn latched(palette: &Palette) -> Look {
    held(
        palette.surface.sunken.background,
        shadow::sunken(palette.dark),
        palette.text.primary,
    )
}

/// A row of the Recessed Well: no fill at rest, its words in the
/// secondary ink; under the pointer it rises to the raised surface with
/// the button's shadow, and sinks a little when pressed.
#[must_use]
pub(crate) fn well_row(palette: &Palette) -> Look {
    Look::new(
        Face::clear().ink(palette.text.secondary),
        Face::fill(palette.surface.raised.background)
            .shadow(shadow::button(palette.dark, false))
            .ink(palette.text.primary),
        motion::ROW_SINK,
    )
}

/// A parent row whose child thread is open: held in the well at 45 %, so
/// the way back up the tree stays legible, its words in the primary ink.
#[must_use]
pub(crate) fn holding(palette: &Palette) -> Look {
    held(
        palette.surface.sunken.background.alpha(0.45),
        Vec::new(),
        palette.text.primary,
    )
}

/// `color` with its red, green and blue multiplied by `factor`, as the CSS
/// `brightness()` filter does.
fn brighten(color: Rgba, factor: f32) -> Rgba {
    let lift = |channel: f32| (channel * factor).clamp(0., 1.);
    Rgba {
        r: lift(color.r),
        g: lift(color.g),
        b: lift(color.b),
        a: color.a,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::press::Progress;

    #[test]
    fn brightness_multiplies_and_clamps() {
        let lifted = brighten(
            Rgba {
                r: 0.5,
                g: 0.99,
                b: 0.,
                a: 0.8,
            },
            1.06,
        );
        assert!((lifted.r - 0.53).abs() < 1e-6 && (lifted.g - 1.).abs() < f32::EPSILON);
        assert!(lifted.b.abs() < f32::EPSILON && (lifted.a - 0.8).abs() < f32::EPSILON);
    }

    #[test]
    fn every_button_sinks_as_the_prototype_and_rows_less() {
        for dark in [false, true] {
            let palette = Palette::for_mode(dark);
            for look in [
                raised(palette),
                primary(palette),
                ghost(palette),
                opened(palette),
                danger(palette),
            ] {
                let pressed = look.at(Progress {
                    hover: 1.,
                    press: 1.,
                    shown: 1.,
                });
                assert!((pressed.scale - 0.96).abs() < 1e-6);
                assert_eq!(pressed.shadow, shadow::button_pressed(dark));
            }
            let pressed = row(palette, palette.text.secondary).at(Progress {
                hover: 1.,
                press: 1.,
                shown: 1.,
            });
            assert!((pressed.scale - 0.99).abs() < 1e-6);
        }
    }
}
