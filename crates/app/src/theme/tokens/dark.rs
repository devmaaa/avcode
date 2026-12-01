//! The dark palette.

use super::{
    AccentTokens, ControlTokens, Elevation, Palette, StateTokens, StateTone, SurfaceLayer,
    SurfaceTokens, TextTokens, hex, hex_alpha,
};

/// Dark theme palette: near-black neutral ground, slightly lifted panels, crisp hairlines.
pub(crate) const DARK: Palette = Palette {
    dark: true,
    surface: SurfaceTokens {
        window: SurfaceLayer {
            background: hex(0x0d0e11),
            gradient_top: hex(0x0d0e11),
            gradient_bottom: hex(0x0d0e11),
            border_outer: hex(0x20232b),
            border_inner: hex_alpha(0xffffff, 0.045),
            elevation: Elevation::None,
        },
        sidebar: SurfaceLayer {
            background: hex(0x111317),
            gradient_top: hex(0x121419),
            gradient_bottom: hex(0x101216),
            border_outer: hex(0x1f222a),
            border_inner: hex_alpha(0xffffff, 0.045),
            elevation: Elevation::None,
        },
        raised: SurfaceLayer {
            background: hex(0x161920),
            gradient_top: hex(0x1a1d25),
            gradient_bottom: hex(0x14171d),
            border_outer: hex(0x050608),
            border_inner: hex_alpha(0xffffff, 0.095),
            elevation: Elevation::Card,
        },
        sunken: SurfaceLayer {
            background: hex(0x090a0d),
            gradient_top: hex(0x08090c),
            gradient_bottom: hex(0x0a0b0f),
            border_outer: hex_alpha(0xffffff, 0.075),
            border_inner: hex_alpha(0x000000, 0.60),
            elevation: Elevation::Sunken,
        },
        overlay: SurfaceLayer {
            background: hex(0x1b1f27),
            gradient_top: hex(0x1f232c),
            gradient_bottom: hex(0x181b23),
            border_outer: hex(0x050608),
            border_inner: hex_alpha(0xffffff, 0.13),
            elevation: Elevation::Overlay,
        },
        scrim: hex_alpha(0x040507, 0.62),
        separator_top: hex(0x06070a),
        separator_bottom: hex_alpha(0xffffff, 0.07),
        divider: hex(0x1f222a),
    },
    text: TextTokens {
        primary: hex(0xedeff4),
        secondary: hex(0xa8b0bf),
        muted: hex(0x8b93a5),
        disabled: hex(0x565e6f),
        on_accent: hex(0xffffff),
        link: hex(0x7aa7fa),
    },
    accent: AccentTokens {
        fill: hex(0x2d63c8),
        hover: hex(0x3871da),
        active: hex(0x2655ae),
        soft: hex(0x142138),
        border: hex(0x264170),
        focus_ring: hex(0x6b9cf6),
        selection: hex(0x233b66),
    },
    control: ControlTokens {
        hover: hex_alpha(0xffffff, 0.065),
        active: hex_alpha(0xffffff, 0.11),
        selected: hex(0x1f2430),
        selected_border: hex_alpha(0xffffff, 0.09),
        secondary_hover: hex(0x272d3b),
    },
    state: StateTokens {
        working: StateTone {
            foreground: hex(0x84b2ff),
            mark: hex(0x639bff),
            background: hex(0x121d31),
            border: hex(0x243c66),
        },
        attention: StateTone {
            foreground: hex(0xf2be6b),
            mark: hex(0xe5a643),
            background: hex(0x261d10),
            border: hex(0x523b19),
        },
        success: StateTone {
            foreground: hex(0x6ed4a1),
            mark: hex(0x4eb984),
            background: hex(0x10241b),
            border: hex(0x1f4a36),
        },
        failure: StateTone {
            foreground: hex(0xf48d9f),
            mark: hex(0xe6677f),
            background: hex(0x2a1319),
            border: hex(0x592430),
        },
        neutral: StateTone {
            foreground: hex(0xb5bdcc),
            mark: hex(0x8b93a5),
            background: hex(0x1c202a),
            border: hex(0x2f3544),
        },
    },
};
