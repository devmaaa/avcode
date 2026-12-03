//! Layered surface, text, accent, state and shadow tokens for light and dark themes.
//!
//! Light and dark palettes are designed independently rather than inverted:
//! dark sits on a near-black neutral ground (`#0d0e11`) with slightly lighter
//! panels and hairline separators; light sits on calm architectural paper
//! (`#fafafa`) with crisp white raised cards and cool-stone chrome.
//!
//! Each surface carries an outer hairline and an inner highlight in the manner
//! of layered tactile cards (inspired by Cult UI's Texture Card, MIT).

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Rgba};

mod dark;
mod light;
pub(crate) mod shadow;

pub(crate) use dark::DARK;
pub(crate) use light::LIGHT;

/// Semantic elevation role for a container surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SurfaceRole {
    /// Base window canvas behind the workspace and title row.
    Window,
    /// Navigation rail and auxiliary side panels.
    Sidebar,
    /// Elevated cards, composer frame, tool cards and permission cards.
    Raised,
    /// Recessed wells for code blocks, diffs, terminal output and inputs.
    Sunken,
    /// Floating surfaces above the workspace: command switcher, menus, dialogs.
    Overlay,
}

/// Semantic status tone for pills, badges, tool indicators and notices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StateKind {
    /// Active turn, streaming output or running tool call.
    Working,
    /// Pending permission request, waiting mode or caution notice.
    Attention,
    /// Completed step, signed-in harness or passing check.
    Success,
    /// Failed turn, rejected command or destructive confirmation.
    Failure,
    /// Quiet informational or idle metadata tag.
    Neutral,
}

/// Color triplet and optional elevation shadow describing one surface layer.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SurfaceLayer {
    /// Solid fill color used when a flat background is needed.
    pub(crate) background: Rgba,
    /// Top stop for subtle vertical luminance texture on cards.
    pub(crate) gradient_top: Rgba,
    /// Bottom stop for subtle vertical luminance texture on cards.
    pub(crate) gradient_bottom: Rgba,
    /// Outer hairline framing the surface against the layer underneath.
    pub(crate) border_outer: Rgba,
    /// Inner highlight hairline (1 device pixel inside `border_outer`).
    pub(crate) border_inner: Rgba,
    /// Whether this layer carries an elevation shadow.
    pub(crate) elevation: Elevation,
}

/// Named elevation tier resolved to `Vec<BoxShadow>` by [`shadow::for_elevation`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Elevation {
    None,
    Sunken,
    Card,
    Overlay,
}

/// Complete five-layer surface stack.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SurfaceTokens {
    pub(crate) window: SurfaceLayer,
    pub(crate) sidebar: SurfaceLayer,
    pub(crate) raised: SurfaceLayer,
    pub(crate) sunken: SurfaceLayer,
    pub(crate) overlay: SurfaceLayer,
    /// Subtle backdrop scrim behind modal overlays.
    pub(crate) scrim: Rgba,
    /// Top/left hairline of a two-tone etched separator inside or between surfaces.
    pub(crate) separator_top: Rgba,
    /// Bottom/right catch-light hairline of an etched separator.
    pub(crate) separator_bottom: Rgba,
    /// Quiet structural divider between panes and card rings.
    pub(crate) divider: Rgba,
    /// Quiet vertical guide line nesting threads inside a working folder.
    pub(crate) folder_guide: Rgba,
    /// Brightened vertical guide line for the active or hovered working folder.
    pub(crate) folder_guide_active: Rgba,
    /// Translucent ring of a control or card (`--edge`).
    pub(crate) edge: Rgba,
    /// The ring of a hovered or open control (`--edge-strong`).
    pub(crate) edge_strong: Rgba,
    /// The quietest ring, around the person's message and inline code
    /// (`--edge-soft`).
    pub(crate) edge_soft: Rgba,
    /// Secondary panel fill: shelf columns and footers, tool strips
    /// (`--paper-soft`).
    pub(crate) paper_soft: Rgba,
}

impl SurfaceTokens {
    /// Resolve one [`SurfaceLayer`] by its semantic [`SurfaceRole`].
    #[must_use]
    pub(crate) const fn layer(&self, role: SurfaceRole) -> SurfaceLayer {
        match role {
            SurfaceRole::Window => self.window,
            SurfaceRole::Sidebar => self.sidebar,
            SurfaceRole::Raised => self.raised,
            SurfaceRole::Sunken => self.sunken,
            SurfaceRole::Overlay => self.overlay,
        }
    }
}

/// Semantic text colors. Every role except `disabled` meets WCAG AA (>= 4.5:1)
/// on all surfaces; verified in `theme::contrast::tests`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TextTokens {
    pub(crate) primary: Rgba,
    pub(crate) secondary: Rgba,
    pub(crate) muted: Rgba,
    pub(crate) disabled: Rgba,
    pub(crate) on_accent: Rgba,
    pub(crate) link: Rgba,
}

/// Single restrained steel-blue accent used for primary actions, active links and focus.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AccentTokens {
    pub(crate) fill: Rgba,
    pub(crate) hover: Rgba,
    pub(crate) active: Rgba,
    pub(crate) soft: Rgba,
    pub(crate) border: Rgba,
    pub(crate) focus_ring: Rgba,
    pub(crate) selection: Rgba,
}

/// Quiet interactive states for chrome controls (icon buttons, sidebar rows, menus).
#[derive(Clone, Copy, Debug)]
pub(crate) struct ControlTokens {
    pub(crate) hover: Rgba,
    pub(crate) active: Rgba,
    pub(crate) selected: Rgba,
    pub(crate) selected_border: Rgba,
    /// Opaque hover fill for secondary buttons of the component library.
    pub(crate) secondary_hover: Rgba,
}

/// The milled button fills: a raised texture button and the primary one.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ButtonTokens {
    pub(crate) top: Rgba,
    pub(crate) bottom: Rgba,
    pub(crate) hover_top: Rgba,
    pub(crate) hover_bottom: Rgba,
    pub(crate) primary_top: Rgba,
    pub(crate) primary_bottom: Rgba,
    pub(crate) primary_border: Rgba,
}

/// The three harness marks' tints: the prototype's neutral glyphs drawn in
/// each harness's brand colour, always beside its name or in a labelled row.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BrandTokens {
    pub(crate) claude: Rgba,
    pub(crate) codex: Rgba,
    pub(crate) antigravity: Rgba,
}

/// Semantic state colors with accessible foreground, graphical mark (>= 3:1),
/// tinted background and matching hairline border.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StateTone {
    pub(crate) foreground: Rgba,
    pub(crate) mark: Rgba,
    pub(crate) background: Rgba,
    pub(crate) border: Rgba,
}

/// Semantic state palette covering every agent and turn status.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StateTokens {
    pub(crate) working: StateTone,
    pub(crate) attention: StateTone,
    pub(crate) success: StateTone,
    pub(crate) failure: StateTone,
    pub(crate) neutral: StateTone,
}

impl StateTokens {
    /// Look up a [`StateTone`] by [`StateKind`].
    #[must_use]
    pub(crate) const fn tone(&self, kind: StateKind) -> StateTone {
        match kind {
            StateKind::Working => self.working,
            StateKind::Attention => self.attention,
            StateKind::Success => self.success,
            StateKind::Failure => self.failure,
            StateKind::Neutral => self.neutral,
        }
    }
}

/// Full theme token set for either light or dark mode.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Palette {
    pub(crate) dark: bool,
    pub(crate) surface: SurfaceTokens,
    pub(crate) text: TextTokens,
    pub(crate) accent: AccentTokens,
    pub(crate) control: ControlTokens,
    pub(crate) button: ButtonTokens,
    pub(crate) brand: BrandTokens,
    pub(crate) state: StateTokens,
}

impl Palette {
    /// Return the static token palette for light (`false`) or dark (`true`) mode.
    #[must_use]
    pub(crate) const fn for_mode(dark: bool) -> &'static Self {
        if dark { &DARK } else { &LIGHT }
    }

    /// Return the active palette for the current GPUI theme mode.
    #[must_use]
    pub(crate) fn of(cx: &App) -> &'static Self {
        Self::for_mode(cx.theme().mode.is_dark())
    }
}

/// Convert a hex RGB value and alpha (0.0..=1.0) into an [`Rgba`] token.
pub(crate) const fn hex_alpha(hex: u32, alpha: f32) -> Rgba {
    Rgba {
        r: ((hex >> 16) & 0xff) as f32 / 255.0,
        g: ((hex >> 8) & 0xff) as f32 / 255.0,
        b: (hex & 0xff) as f32 / 255.0,
        a: alpha,
    }
}

/// Convert an opaque 24-bit hex RGB color into an [`Rgba`] token.
pub(crate) const fn hex(value: u32) -> Rgba {
    hex_alpha(value, 1.0)
}
