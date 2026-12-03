//! App colors, typography, spacing, motion and surface tokens shared by the
//! window and its components.
//!
//! New code should prefer the structured token modules ([`tokens`], [`scale`],
//! [`motion`], [`contrast`]) and [`crate::surface`] primitives. The top-level
//! pixel constants remain for existing views while they migrate.

#[cfg(test)]
pub(crate) mod contrast;
// The token modules are the full vocabulary the screens adopt in the next
// design round; until then some names are used only by the gallery scene.
#[allow(dead_code, reason = "tokens ready for the next design round")]
pub(crate) mod motion;
#[allow(dead_code, reason = "tokens ready for the next design round")]
pub(crate) mod scale;
#[allow(dead_code, reason = "tokens ready for the next design round")]
pub(crate) mod tokens;

use gpui_kit::component::input::CursorBlink;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Pixels, Window, px};
use std::time::Duration;

use crate::preferences::{self, Appearance};

pub(crate) const MIN_WIDTH: Pixels = px(670.);
pub(crate) const MIN_HEIGHT: Pixels = px(440.);
pub(crate) const SMALL: Pixels = px(12.);
pub(crate) const MONO_LINE: Pixels = px(19.);
pub(crate) const SIDEBAR_MAX_SHARE: f32 = 0.42;
/// The sidebar's width with its rail, by window width: 274 + 2 above 920
/// (the handoff's locked width), 224 + 2 up to 920, 204 + 2 up to 720.
pub(crate) const SIDEBAR_STEPS: [(Pixels, Pixels); 2] =
    [(px(920.), px(276.)), (px(720.), px(226.))];
pub(crate) const SIDEBAR_NARROW: Pixels = px(206.);
pub(crate) const SIDEBAR_COMPACT: u16 = 226;
pub(crate) const SIDEBAR_WIDE: u16 = 390;
pub(crate) const SIDEBAR_GRAB: Pixels = px(6.);
pub(crate) const SWITCHER_WIDTH: Pixels = px(540.);
pub(crate) const SWITCHER_HEIGHT: Pixels = px(422.);
/// The switcher card's height without its result rows: the search field
/// with its padding, the rule under it, and the footer.
pub(crate) const SWITCHER_CHROME: Pixels = px(84.);
pub(crate) const PANEL: Pixels = px(208.);
pub(crate) const COLUMN: Pixels = px(804.);
pub(crate) const EDGE: Pixels = px(16.);
pub(crate) const GAP: Pixels = px(8.);
pub(crate) const INSET: Pixels = px(4.);
pub(crate) const OVERDRAW: Pixels = px(180.);
pub(crate) const PANEL_BREAKPOINT: Pixels = px(920.);

pub(crate) fn sidebar_width(saved: Option<u16>, available: Pixels) -> Pixels {
    let auto = SIDEBAR_STEPS
        .iter()
        .find(|(above, _)| available > *above)
        .map_or(SIDEBAR_NARROW, |&(_, width)| width);
    let width = saved.map_or(auto, |width| px(f32::from(width)));
    width
        .min(available * SIDEBAR_MAX_SHARE)
        .min(px(f32::from(preferences::MAX_WIDTH)))
}

pub(crate) fn apply_appearance(choice: Appearance, window: &Window, cx: &mut App) {
    let mode = match choice {
        Appearance::System => window.appearance().into(),
        Appearance::Light => ThemeMode::Light,
        Appearance::Dark => ThemeMode::Dark,
    };
    install(mode, cx);
    caret_policy(window.is_window_active(), cx);
}

pub(crate) fn caret_policy(active: bool, cx: &mut App) {
    let policy = if active {
        CursorBlink::blinking(Duration::from_millis(500)).with_idle_timeout(Duration::from_secs(5))
    } else {
        CursorBlink::steady()
    };
    if Theme::global(cx).cursor_blink != policy
        || gpui_kit::base::Theme::global(cx).cursor_blink != policy
    {
        Theme::update(cx, |theme| theme.cursor_blink = policy);
    }
}

pub(crate) fn install(mode: ThemeMode, cx: &mut App) {
    #[cfg(feature = "highlighting")]
    crate::highlight::CodeColors::prepare();
    let dark = mode.is_dark();
    let p = tokens::Palette::for_mode(dark);
    Theme::change(mode, None, cx);
    Theme::update(cx, |theme| {
        theme.background = p.surface.window.background.into();
        theme.foreground = p.text.primary.into();
        theme.sidebar = p.surface.sidebar.background.into();
        theme.sidebar_foreground = theme.foreground;
        theme.secondary = p.control.selected.into();
        theme.secondary_foreground = theme.foreground;
        theme.muted = p.surface.sunken.background.into();
        theme.muted_foreground = p.text.muted.into();
        theme.border = p.surface.edge.into();
        theme.input = theme.border;
        theme.popover = p.surface.overlay.background.into();
        theme.popover_foreground = theme.foreground;
        theme.overlay = p.surface.scrim.into();
        theme.primary = p.accent.fill.into();
        theme.primary_foreground = p.text.on_accent.into();
        theme.primary_hover = p.accent.hover.into();
        theme.primary_active = p.accent.active.into();
        theme.button_primary = theme.primary;
        theme.button_primary_foreground = theme.primary_foreground;
        theme.button_primary_hover = theme.primary_hover;
        theme.button_primary_active = theme.primary_active;
        theme.button_secondary = theme.secondary;
        theme.button_secondary_foreground = theme.secondary_foreground;
        theme.button_secondary_hover = p.control.secondary_hover.into();
        theme.button_hover = p.control.secondary_hover.into();
        theme.button_active = p.control.secondary_hover.into();
        theme.button_secondary_active = theme.button_secondary_hover;
        theme.ring = p.accent.focus_ring.into();
        theme.accent = p.control.selected.into();
        theme.accent_foreground = theme.foreground;
        theme.link = p.text.link.into();
        theme.link_hover = theme.link;
        theme.link_active = theme.link;
        theme.selection = p.accent.selection.into();
        theme.success = p.state.success.foreground.into();
        theme.danger = p.state.failure.foreground.into();
        theme.warning = p.state.attention.foreground.into();
        theme.table = theme.background;
        theme.table_even = theme.background;
        theme.table_head = theme.secondary;
        theme.table_head_foreground = theme.foreground;
        theme.table_hover = theme.muted;
        theme.font_size = scale::typography::PROSE.size;
        theme.mono_font_size = SMALL;
        // Buttons, inputs and menus of the component library take the
        // control radius, so they sit concentrically inside the cards.
        theme.radius = scale::radius::SM;
        theme.radius_lg = scale::radius::MD;
    });
    #[cfg(feature = "highlighting")]
    crate::highlight::CodeColors::install(cx);
}
