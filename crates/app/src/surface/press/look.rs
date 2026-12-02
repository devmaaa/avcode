//! What a pressable control looks like at rest, under the pointer and
//! pressed, and the look in between: pure data, mixed by how far each state
//! has come.

use gpui_kit::{BoxShadow, Hsla, Pixels, Rgba, px};

/// One painted state of a control: its fill (a vertical gradient, equal
/// stops for a flat fill), its ring, its shadow stack and the colour of its
/// words and glyphs.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Face {
    pub(crate) top: Hsla,
    pub(crate) bottom: Hsla,
    pub(crate) border: Hsla,
    pub(crate) shadow: Vec<BoxShadow>,
    pub(crate) ink: Option<Hsla>,
}

impl Face {
    /// Nothing painted: no fill, no ring, no shadow.
    #[must_use]
    pub(crate) fn clear() -> Self {
        Self::fill(gpui_kit::transparent_black())
    }

    /// A flat fill.
    #[must_use]
    pub(crate) fn fill(color: impl Into<Hsla>) -> Self {
        let color = color.into();
        Self::gradient(color, color)
    }

    /// A vertical gradient from `top` to `bottom`.
    #[must_use]
    pub(crate) fn gradient(top: impl Into<Hsla>, bottom: impl Into<Hsla>) -> Self {
        Self {
            top: top.into(),
            bottom: bottom.into(),
            border: gpui_kit::transparent_black(),
            shadow: Vec::new(),
            ink: None,
        }
    }

    #[must_use]
    pub(crate) fn ring(mut self, color: impl Into<Hsla>) -> Self {
        self.border = color.into();
        self
    }

    #[must_use]
    pub(crate) fn shadow(mut self, shadow: Vec<BoxShadow>) -> Self {
        self.shadow = shadow;
        self
    }

    #[must_use]
    pub(crate) fn ink(mut self, color: impl Into<Hsla>) -> Self {
        self.ink = Some(color.into());
        self
    }
}

/// The three faces of a control, how far it sinks when pressed and how
/// wide its ring is.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Look {
    pub(crate) rest: Face,
    pub(crate) hover: Face,
    pub(crate) pressed: Face,
    pub(crate) sink: f32,
    pub(crate) ring: Pixels,
}

impl Look {
    /// A look whose pressed face is its hover face: a row that only sinks.
    #[must_use]
    pub(crate) fn new(rest: Face, hover: Face, sink: f32) -> Self {
        Self {
            pressed: hover.clone(),
            rest,
            hover,
            sink,
            ring: px(0.),
        }
    }

    #[must_use]
    pub(crate) fn pressed(mut self, pressed: Face) -> Self {
        self.pressed = pressed;
        self
    }

    #[must_use]
    pub(crate) fn ring(mut self, width: Pixels) -> Self {
        self.ring = width;
        self
    }

    /// The same face in every state: a control held in one look (an open
    /// pill, the selected row) that still sinks under a press.
    #[must_use]
    pub(crate) fn held(face: Face, sink: f32) -> Self {
        Self::new(face.clone(), face, sink)
    }

    /// The rest face at `opacity`, flat and the same in every state: a
    /// control that cannot act (`:disabled { opacity; box-shadow: none }`).
    #[must_use]
    pub(crate) fn dimmed(self, opacity: f32) -> Self {
        let fade = |color: Hsla| color.opacity(opacity);
        let face = Face {
            top: fade(self.rest.top),
            bottom: fade(self.rest.bottom),
            border: fade(self.rest.border),
            shadow: Vec::new(),
            ink: self.rest.ink.map(fade),
        };
        Self {
            sink: 1.,
            ..Self::held(face, 1.).ring(self.ring)
        }
    }

    /// The look at `progress`: the hover face over the rest face by how far
    /// the hover has come, the pressed face over both by how far the press
    /// has come. Shadows cross-fade; colours mix with their alpha.
    #[must_use]
    pub(crate) fn at(&self, progress: Progress) -> Mixed {
        let hover = progress.hover.clamp(0., 1.);
        let press = progress.press.clamp(0., 1.);
        let blend = |pick: fn(&Face) -> Hsla| {
            mix(
                mix(pick(&self.rest), pick(&self.hover), hover),
                pick(&self.pressed),
                press,
            )
        };
        let ink = match (self.rest.ink, self.hover.ink, self.pressed.ink) {
            (Some(rest), Some(over), Some(down)) => Some(mix(mix(rest, over, hover), down, press)),
            (rest, _, _) => rest,
        };
        let weights = [
            (&self.rest, (1. - hover) * (1. - press)),
            (&self.hover, hover * (1. - press)),
            (&self.pressed, press),
        ];
        let shadow = weights
            .into_iter()
            .filter(|(_, weight)| *weight > f32::EPSILON)
            .flat_map(|(face, weight)| {
                face.shadow.iter().map(move |layer| BoxShadow {
                    color: layer.color.opacity(weight),
                    ..layer.clone()
                })
            })
            .collect();
        Mixed {
            top: blend(|face| face.top),
            bottom: blend(|face| face.bottom),
            border: blend(|face| face.border),
            shadow,
            ink,
            scale: 1. - (1. - self.sink) * press,
        }
    }
}

/// How far each state has come, from 0 to 1: the pointer over the control,
/// the press, and the quiet parts the control shows while hovered or held
/// (a row's menu, a folder's chevron).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Progress {
    pub(crate) hover: f32,
    pub(crate) press: f32,
    pub(crate) shown: f32,
}

/// A look between faces, ready to paint.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mixed {
    pub(crate) top: Hsla,
    pub(crate) bottom: Hsla,
    pub(crate) border: Hsla,
    pub(crate) shadow: Vec<BoxShadow>,
    pub(crate) ink: Option<Hsla>,
    /// How large the painted box is against the control's bounds.
    pub(crate) scale: f32,
}

/// Mix two colours as CSS transitions do: in sRGB with premultiplied alpha,
/// so fading from transparent never passes through grey.
#[must_use]
fn mix(from: Hsla, to: Hsla, t: f32) -> Hsla {
    if t <= 0. {
        return from;
    }
    if t >= 1. {
        return to;
    }
    let (a, b) = (Rgba::from(from), Rgba::from(to));
    let alpha = a.a + (b.a - a.a) * t;
    if alpha <= f32::EPSILON {
        return gpui_kit::transparent_black();
    }
    let channel = |x: f32, y: f32| (x * a.a * (1. - t) + y * b.a * t) / alpha;
    Hsla::from(Rgba {
        r: channel(a.r, b.r),
        g: channel(a.g, b.g),
        b: channel(a.b, b.b),
        a: alpha,
    })
}

#[cfg(test)]
mod tests {
    use gpui_kit::{point, rgb, rgba};

    use super::*;

    fn close(a: Hsla, b: Hsla) -> bool {
        let (a, b) = (Rgba::from(a), Rgba::from(b));
        [(a.r, b.r), (a.g, b.g), (a.b, b.b), (a.a, b.a)]
            .iter()
            .all(|(x, y)| (x - y).abs() < 2e-3)
    }

    fn shadow(alpha: f32) -> BoxShadow {
        BoxShadow::new(px(0.), px(1.), Hsla::from(rgba(0x11131800)).alpha(alpha))
    }

    fn look() -> Look {
        Look::new(
            Face::clear().ink(rgb(0x555555)),
            Face::fill(rgb(0xeeeeee))
                .ink(rgb(0x111111))
                .shadow(vec![shadow(0.1)]),
            0.96,
        )
        .pressed(
            Face::fill(rgb(0xeeeeee))
                .ink(rgb(0x111111))
                .shadow(vec![shadow(0.2).inset()]),
        )
    }

    #[test]
    fn fading_from_clear_keeps_the_colour_and_grows_its_alpha() {
        let half = mix(gpui_kit::transparent_black(), rgb(0xff0000).into(), 0.5);
        assert!(close(half, Hsla::from(rgba(0xff000080))));
    }

    #[test]
    fn the_ends_are_the_faces() {
        let look = look();
        let rest = look.at(Progress::default());
        assert!(close(rest.top, look.rest.top) && rest.shadow.is_empty());
        assert!((rest.scale - 1.).abs() < f32::EPSILON);
        let hover = look.at(Progress {
            hover: 1.,
            ..Progress::default()
        });
        assert_eq!(hover.shadow, look.hover.shadow);
        let pressed = look.at(Progress {
            hover: 1.,
            press: 1.,
            shown: 1.,
        });
        assert_eq!(pressed.shadow, look.pressed.shadow);
        assert!((pressed.scale - 0.96).abs() < 1e-6);
        assert!(
            pressed
                .ink
                .is_some_and(|ink| close(ink, rgb(0x111111).into()))
        );
    }

    #[test]
    fn halfway_the_shadows_cross_fade_and_the_box_is_half_sunk() {
        let mixed = look().at(Progress {
            hover: 1.,
            press: 0.5,
            shown: 1.,
        });
        assert_eq!(mixed.shadow.len(), 2);
        assert!((mixed.shadow[0].color.a - 0.05).abs() < 1e-4);
        assert!(mixed.shadow[1].inset && (mixed.shadow[1].color.a - 0.1).abs() < 1e-4);
        assert!((mixed.scale - 0.98).abs() < 1e-6);
        assert_eq!(mixed.shadow[0].offset, point(px(0.), px(1.)));
    }

    #[test]
    fn a_held_look_never_changes_but_still_sinks() {
        let look = Look::held(Face::fill(rgb(0xdddddd)), 0.99);
        let pressed = look.at(Progress {
            hover: 1.,
            press: 1.,
            shown: 1.,
        });
        assert!(close(pressed.top, rgb(0xdddddd).into()));
        assert!((pressed.scale - 0.99).abs() < 1e-6);
    }
}
