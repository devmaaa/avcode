//! Elevation shadows paired with each [`Elevation`] tier and theme mode.

use gpui_kit::{BoxShadow, Hsla, point, px};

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

/// Subtle top inset shadow for recessed code, terminal and input wells.
#[must_use]
pub(crate) fn sunken(dark: bool) -> Vec<BoxShadow> {
    let color: Hsla = if dark {
        hex_alpha(0x000000, 0.45).into()
    } else {
        hex_alpha(0x0f141e, 0.05).into()
    };
    vec![BoxShadow {
        color,
        offset: point(px(0.), px(1.)),
        blur_radius: px(2.),
        spread_radius: px(0.),
        inset: true,
    }]
}

/// Restrained grounding shadow for raised texture cards.
#[must_use]
pub(crate) fn card(dark: bool) -> Vec<BoxShadow> {
    if dark {
        vec![
            BoxShadow {
                color: hex_alpha(0x000000, 0.42).into(),
                offset: point(px(0.), px(1.)),
                blur_radius: px(2.),
                spread_radius: px(0.),
                inset: false,
            },
            BoxShadow {
                color: hex_alpha(0x000000, 0.24).into(),
                offset: point(px(0.), px(4.)),
                blur_radius: px(12.),
                spread_radius: px(-2.),
                inset: false,
            },
        ]
    } else {
        vec![
            BoxShadow {
                color: hex_alpha(0x0f141e, 0.06).into(),
                offset: point(px(0.), px(1.)),
                blur_radius: px(2.),
                spread_radius: px(-1.),
                inset: false,
            },
            BoxShadow {
                color: hex_alpha(0x0f141e, 0.04).into(),
                offset: point(px(0.), px(2.)),
                blur_radius: px(6.),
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
                blur_radius: px(32.),
                spread_radius: px(-4.),
                inset: false,
            },
            BoxShadow {
                color: hex_alpha(0x000000, 0.35).into(),
                offset: point(px(0.), px(2.)),
                blur_radius: px(8.),
                spread_radius: px(0.),
                inset: false,
            },
        ]
    } else {
        vec![
            BoxShadow {
                color: hex_alpha(0x0f141e, 0.12).into(),
                offset: point(px(0.), px(10.)),
                blur_radius: px(28.),
                spread_radius: px(-4.),
                inset: false,
            },
            BoxShadow {
                color: hex_alpha(0x0f141e, 0.06).into(),
                offset: point(px(0.), px(2.)),
                blur_radius: px(6.),
                spread_radius: px(0.),
                inset: false,
            },
        ]
    }
}
