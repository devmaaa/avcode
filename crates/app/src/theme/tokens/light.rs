//! The light palette.

use super::{
    AccentTokens, ControlTokens, Elevation, Palette, StateTokens, StateTone, SurfaceLayer,
    SurfaceTokens, TextTokens, hex, hex_alpha,
};

/// Light theme palette: calm architectural paper with crisp hairline depth.
pub(crate) const LIGHT: Palette = Palette {
    dark: false,
    surface: SurfaceTokens {
        window: SurfaceLayer {
            background: hex(0xfafafa),
            gradient_top: hex(0xfafafa),
            gradient_bottom: hex(0xfafafa),
            border_outer: hex_alpha(0x0f141e, 0.10),
            border_inner: hex_alpha(0xffffff, 0.90),
            elevation: Elevation::None,
        },
        sidebar: SurfaceLayer {
            background: hex(0xf2f3f6),
            gradient_top: hex(0xf3f4f7),
            gradient_bottom: hex(0xf0f1f4),
            border_outer: hex(0xe1e4eb),
            border_inner: hex_alpha(0xffffff, 0.85),
            elevation: Elevation::None,
        },
        raised: SurfaceLayer {
            background: hex(0xffffff),
            gradient_top: hex(0xffffff),
            gradient_bottom: hex(0xf8f9fb),
            border_outer: hex_alpha(0x0f141e, 0.12),
            border_inner: hex_alpha(0xffffff, 0.94),
            elevation: Elevation::Card,
        },
        sunken: SurfaceLayer {
            background: hex(0xf1f3f6),
            gradient_top: hex(0xf0f2f5),
            gradient_bottom: hex(0xf3f5f8),
            border_outer: hex_alpha(0x0f141e, 0.11),
            border_inner: hex_alpha(0xffffff, 0.72),
            elevation: Elevation::Sunken,
        },
        overlay: SurfaceLayer {
            background: hex(0xffffff),
            gradient_top: hex(0xffffff),
            gradient_bottom: hex(0xfafbfc),
            border_outer: hex_alpha(0x0f141e, 0.14),
            border_inner: hex_alpha(0xffffff, 0.96),
            elevation: Elevation::Overlay,
        },
        scrim: hex_alpha(0x0f141e, 0.28),
        separator_top: hex_alpha(0x0f141e, 0.09),
        separator_bottom: hex_alpha(0xffffff, 0.90),
        divider: hex(0xe2e5ec),
    },
    text: TextTokens {
        primary: hex(0x14171f),
        secondary: hex(0x474e5e),
        muted: hex(0x5a6273),
        disabled: hex(0x8d95a5),
        on_accent: hex(0xffffff),
        link: hex(0x2253b3),
    },
    accent: AccentTokens {
        fill: hex(0x2559bd),
        hover: hex(0x1e4ca6),
        active: hex(0x19408c),
        soft: hex(0xebf2fd),
        border: hex(0xbfd4f7),
        focus_ring: hex(0x295ec4),
        selection: hex(0xdbe8fc),
    },
    control: ControlTokens {
        hover: hex_alpha(0x0f141e, 0.055),
        active: hex_alpha(0x0f141e, 0.095),
        selected: hex(0xe6ebf3),
        selected_border: hex_alpha(0x0f141e, 0.10),
        secondary_hover: hex(0xdde3ee),
    },
    state: StateTokens {
        working: StateTone {
            foreground: hex(0x1b4ca3),
            mark: hex(0x2563d4),
            background: hex(0xedf3fc),
            border: hex(0xc5d8f6),
        },
        attention: StateTone {
            foreground: hex(0x854b08),
            mark: hex(0xb5670e),
            background: hex(0xfdf5e8),
            border: hex(0xebd0a2),
        },
        success: StateTone {
            foreground: hex(0x18663f),
            mark: hex(0x1f8050),
            background: hex(0xebf7f0),
            border: hex(0xb8e0c9),
        },
        failure: StateTone {
            foreground: hex(0x9e2238),
            mark: hex(0xc22e48),
            background: hex(0xfceef1),
            border: hex(0xefc3cb),
        },
        neutral: StateTone {
            foreground: hex(0x474e5e),
            mark: hex(0x687082),
            background: hex(0xeef0f4),
            border: hex(0xd8dce4),
        },
    },
};
