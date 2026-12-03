//! Elevation shadows paired with each [`Elevation`] tier and theme mode.

use gpui_kit::{BoxShadow, Pixels, point, px};

use super::{Elevation, hex_alpha};

/// Resolve the shadow stack for `elevation` in light or dark mode.
#[must_use]
pub(crate) fn for_elevation(elevation: Elevation, dark: bool) -> Vec<BoxShadow> {
    match elevation {
        Elevation::None => none(),
        Elevation::Sunken => sunken(dark),
        Elevation::Card => card(dark),
        Elevation::Overlay => overlay(dark),
    }
}

/// Flat surface with no drop or inset shadow.
#[must_use]
pub(crate) fn none() -> Vec<BoxShadow> {
    Vec::new()
}

/// Milled well: an inset top shadow and an inset hairline ring
/// (`--shadow-well`), for search wells, target wells, the Recessed Latch
/// and the Recessed Well.
#[must_use]
pub(crate) fn sunken(dark: bool) -> Vec<BoxShadow> {
    if dark {
        vec![
            layer(0x000000, 0.65, (0., 1.5, 3., 0.), true),
            layer(0xffffff, 0.05, (0., 0., 0., 1.), true),
        ]
    } else {
        vec![
            layer(0x111318, 0.07, (0., 1., 2., 0.), true),
            layer(0x111318, 0.065, (0., 0., 0., 1.), true),
        ]
    }
}

/// The composer card (`--shadow-composer`).
#[must_use]
pub(crate) fn composer(dark: bool) -> Vec<BoxShadow> {
    if dark {
        vec![
            layer(0xffffff, 0.07, (0., 1., 0., 0.), true),
            layer(0xffffff, 0.085, (0., 0., 0., 1.), false),
            layer(0x000000, 0.72, (0., 16., 36., -12.), false),
        ]
    } else {
        vec![
            layer(0xffffff, 0.98, (0., 1., 0., 0.), true),
            layer(0x111318, 0.11, (0., 0., 0., 1.), false),
            layer(0x111318, 0.15, (0., 12., 30., -12.), false),
        ]
    }
}

/// A raised texture button at rest (`--shadow-btn`) or under the pointer
/// (`--shadow-btn-hover`).
#[must_use]
pub(crate) fn button(dark: bool, hover: bool) -> Vec<BoxShadow> {
    match (dark, hover) {
        (false, false) => vec![
            layer(0xffffff, 1., (0., 1., 0., 0.), true),
            layer(0x111318, 0.05, (0., -1., 0., 0.), true),
            layer(0x111318, 0.06, (0., 1., 2., 0.), false),
        ],
        (false, true) => vec![
            layer(0xffffff, 1., (0., 1., 0., 0.), true),
            layer(0x111318, 0.07, (0., -1., 0., 0.), true),
            layer(0x111318, 0.09, (0., 2., 5., 0.), false),
        ],
        (true, false) => vec![
            layer(0xffffff, 0.075, (0., 1., 0., 0.), true),
            layer(0x000000, 0.52, (0., -1., 0., 0.), true),
            layer(0x000000, 0.45, (0., 1., 2., 0.), false),
        ],
        (true, true) => vec![
            layer(0xffffff, 0.11, (0., 1., 0., 0.), true),
            layer(0x000000, 0.56, (0., -1., 0., 0.), true),
            layer(0x000000, 0.54, (0., 2., 6., 0.), false),
        ],
    }
}

/// A pressed texture button (`--shadow-btn-active`).
#[must_use]
pub(crate) fn button_pressed(dark: bool) -> Vec<BoxShadow> {
    if dark {
        vec![
            layer(0x000000, 0.70, (0., 1., 2., 0.), true),
            layer(0xffffff, 0.045, (0., 1., 0., 0.), false),
        ]
    } else {
        vec![
            layer(0x111318, 0.12, (0., 1., 2., 0.), true),
            layer(0xffffff, 0.7, (0., 1., 0., 0.), false),
        ]
    }
}

/// The primary button (`--shadow-primary`).
#[must_use]
pub(crate) fn primary(dark: bool) -> Vec<BoxShadow> {
    if dark {
        vec![
            layer(0xffffff, 1., (0., 1., 0., 0.), true),
            layer(0x000000, 0.18, (0., -1., 0., 0.), true),
            layer(0x000000, 0.45, (0., 1., 3., 0.), false),
        ]
    } else {
        vec![
            layer(0xffffff, 0.18, (0., 1., 0., 0.), true),
            layer(0x000000, 0.35, (0., -1., 0., 0.), true),
            layer(0x111318, 0.22, (0., 1., 3., 0.), false),
        ]
    }
}

/// The raised thumb of a segmented choice: the active harness tab, the
/// chosen reasoning level (`--shadow-thumb`).
#[must_use]
pub(crate) fn thumb(dark: bool) -> Vec<BoxShadow> {
    if dark {
        vec![
            layer(0x000000, 0.65, (0., 1., 3., 0.), false),
            layer(0xffffff, 0.09, (0., 1., 0., 0.), true),
            layer(0xffffff, 0.07, (0., 0., 0., 1.), false),
        ]
    } else {
        vec![
            layer(0x111318, 0.11, (0., 1., 2.5, 0.), false),
            layer(0x111318, 0.07, (0., 0., 0., 1.), false),
            layer(0xffffff, 1., (0., 1., 0., 0.), true),
        ]
    }
}

/// A floating sheet over the window: Settings, the directory navigator
/// (`--shadow-modal`).
#[must_use]
pub(crate) fn modal(dark: bool) -> Vec<BoxShadow> {
    if dark {
        vec![
            layer(0xffffff, 0.06, (0., 1., 0., 0.), true),
            layer(0xffffff, 0.075, (0., 0., 0., 1.), false),
            layer(0x000000, 0.82, (0., 36., 96., 0.), false),
        ]
    } else {
        vec![
            layer(0x111318, 0.10, (0., 0., 0., 1.), false),
            layer(0x111318, 0.28, (0., 32., 80., -16.), false),
        ]
    }
}

/// The milled key cap (`.kbd`).
#[must_use]
pub(crate) fn key_cap(dark: bool) -> Vec<BoxShadow> {
    if dark {
        vec![
            layer(0x000000, 0.6, (0., 1., 2., 0.), true),
            layer(0xffffff, 0.08, (0., 1., 0., 0.), false),
        ]
    } else {
        vec![
            layer(0x111318, 0.08, (0., 1., 1.5, 0.), true),
            layer(0xffffff, 0.7, (0., 1., 0., 0.), false),
        ]
    }
}

/// A CSS blur radius as GPUI's: CSS blurs with a Gaussian whose standard
/// deviation is half the radius, GPUI takes the deviation itself, so the
/// design's values are halved or every shadow spreads twice as far.
fn css_blur(radius: f32) -> Pixels {
    px(radius / 2.)
}

/// One shadow layer: colour, alpha, (x, y, blur, spread), inset.
fn layer(
    hex: u32,
    alpha: f32,
    (x, y, blur, spread): (f32, f32, f32, f32),
    inset: bool,
) -> BoxShadow {
    BoxShadow {
        color: hex_alpha(hex, alpha).into(),
        offset: point(px(x), px(y)),
        blur_radius: css_blur(blur),
        spread_radius: px(spread),
        inset,
    }
}

/// Restrained grounding shadow for raised texture cards.
#[must_use]
pub(crate) fn card(dark: bool) -> Vec<BoxShadow> {
    if dark {
        vec![
            BoxShadow {
                color: hex_alpha(0x000000, 0.42).into(),
                offset: point(px(0.), px(1.)),
                blur_radius: css_blur(2.),
                spread_radius: px(0.),
                inset: false,
            },
            BoxShadow {
                color: hex_alpha(0x000000, 0.24).into(),
                offset: point(px(0.), px(4.)),
                blur_radius: css_blur(12.),
                spread_radius: px(-2.),
                inset: false,
            },
        ]
    } else {
        vec![
            BoxShadow {
                color: hex_alpha(0x0f141e, 0.06).into(),
                offset: point(px(0.), px(1.)),
                blur_radius: css_blur(2.),
                spread_radius: px(-1.),
                inset: false,
            },
            BoxShadow {
                color: hex_alpha(0x0f141e, 0.04).into(),
                offset: point(px(0.), px(2.)),
                blur_radius: css_blur(6.),
                spread_radius: px(0.),
                inset: false,
            },
        ]
    }
}

/// Elevated shadow stack for floating command switchers, menus and modals.
#[must_use]
pub(crate) fn overlay(dark: bool) -> Vec<BoxShadow> {
    if dark {
        vec![
            BoxShadow {
                color: hex_alpha(0x000000, 0.55).into(),
                offset: point(px(0.), px(12.)),
                blur_radius: css_blur(32.),
                spread_radius: px(-4.),
                inset: false,
            },
            BoxShadow {
                color: hex_alpha(0x000000, 0.35).into(),
                offset: point(px(0.), px(2.)),
                blur_radius: css_blur(8.),
                spread_radius: px(0.),
                inset: false,
            },
        ]
    } else {
        vec![
            BoxShadow {
                color: hex_alpha(0x0f141e, 0.12).into(),
                offset: point(px(0.), px(10.)),
                blur_radius: css_blur(28.),
                spread_radius: px(-4.),
                inset: false,
            },
            BoxShadow {
                color: hex_alpha(0x0f141e, 0.06).into(),
                offset: point(px(0.), px(2.)),
                blur_radius: css_blur(6.),
                spread_radius: px(0.),
                inset: false,
            },
        ]
    }
}

// Dock part: the Decision Deck's cards (handoff 4.3).

/// The deck's front card (`--shadow-deck-0`).
#[must_use]
pub(crate) fn deck_front(dark: bool) -> Vec<BoxShadow> {
    if dark {
        vec![
            layer(0xffffff, 0.07, (0., 1., 0., 0.), true),
            layer(0xffffff, 0.085, (0., 0., 0., 1.), false),
            layer(0x000000, 0.62, (0., -8., 26., -8.), false),
        ]
    } else {
        vec![
            layer(0xffffff, 0.98, (0., 1., 0., 0.), true),
            layer(0x111318, 0.11, (0., 0., 0., 1.), false),
            layer(0x111318, 0.10, (0., -6., 22., -8.), false),
        ]
    }
}

/// A card behind the front one and the tucked bar (`--shadow-deck-back`).
#[must_use]
pub(crate) fn deck_back(dark: bool) -> Vec<BoxShadow> {
    if dark {
        vec![
            layer(0xffffff, 0.05, (0., 1., 0., 0.), true),
            layer(0xffffff, 0.065, (0., 0., 0., 1.), false),
            layer(0x000000, 0.48, (0., -4., 12., -4.), false),
        ]
    } else {
        vec![
            layer(0xffffff, 0.85, (0., 1., 0., 0.), true),
            layer(0x111318, 0.09, (0., 0., 0., 1.), false),
            layer(0x111318, 0.07, (0., -2., 10., -4.), false),
        ]
    }
}
