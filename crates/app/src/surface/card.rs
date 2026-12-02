//! Layered surface container and parts in the Texture Card manner.
//!
//! The two-border concentric frame and two-tone etched separator are inspired by
//! Cult UI's `TextureCard` (MIT License, nolly-studio/cult-ui), implemented
//! natively in GPUI using device-pixel hairlines and [`crate::theme::scale::concentric_radius`].

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::scale::{border, concentric_radius, radius, space, typography};
use crate::theme::tokens::{Palette, StateKind, SurfaceRole, shadow};

/// A tactile layered surface with an outer hairline, a concentric inner highlight
/// and a subtle vertical luminance slope.
///
/// Use [`SurfaceRole::Raised`] for cards, tool containers, composer frames and
/// permission cards; [`SurfaceRole::Sunken`] for code blocks and terminal wells;
/// [`SurfaceRole::Overlay`] for command switchers, menus and dialogs.
#[derive(IntoElement)]
pub(crate) struct TextureCard {
    role: SurfaceRole,
    outer_radius: Pixels,
    accent_state: Option<StateKind>,
    gradient: bool,
    fill: bool,
    children: Vec<AnyElement>,
}

impl TextureCard {
    /// Start a raised texture card (`SurfaceRole::Raised`, `radius::LG`).
    #[must_use]
    pub(crate) fn raised() -> Self {
        Self::new(SurfaceRole::Raised).rounded(radius::LG)
    }

    /// Start a sunken surface well (`SurfaceRole::Sunken`, `radius::MD`).
    #[must_use]
    pub(crate) fn sunken() -> Self {
        Self::new(SurfaceRole::Sunken).rounded(radius::MD)
    }

    /// Start a layered surface for any [`SurfaceRole`].
    #[must_use]
    pub(crate) fn new(role: SurfaceRole) -> Self {
        Self {
            role,
            outer_radius: radius::LG,
            accent_state: None,
            gradient: true,
            fill: false,
            children: Vec::new(),
        }
    }

    /// Override the outer corner radius; the inner highlight radius is computed
    /// concentrically from this value minus the outer hairline width.
    #[must_use]
    pub(crate) fn rounded(mut self, outer: Pixels) -> Self {
        self.outer_radius = outer;
        self
    }

    /// Tint the outer border with a semantic [`StateKind`] (for example
    /// [`StateKind::Attention`] on a pending permission card).
    #[must_use]
    pub(crate) fn state_border(mut self, state: StateKind) -> Self {
        self.accent_state = Some(state);
        self
    }

    /// Let the card take its parent's height and its content column grow, for
    /// a card that holds a scrolling list.
    #[must_use]
    pub(crate) fn fill(mut self) -> Self {
        self.fill = true;
        self
    }

    /// Toggle the subtle vertical luminance gradient (enabled by default).
    #[must_use]
    pub(crate) fn flat(mut self) -> Self {
        self.gradient = false;
        self
    }
}

impl ParentElement for TextureCard {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for TextureCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = Palette::of(cx);
        let layer = palette.surface.layer(self.role);
        let hairline = border::hairline(window.scale_factor());
        let inner_radius = concentric_radius(self.outer_radius, hairline);
        let outer_border = self
            .accent_state
            .map_or(layer.border_outer, |kind| palette.state.tone(kind).border);
        let inner_border = inner_highlight_color(layer.border_inner, self.accent_state, palette);
        let shadows = shadow::for_elevation(layer.elevation, palette.dark);
        #[cfg(feature = "snapshots")]
        let shadows = crate::snapshots::measure::work::card(shadows);

        let inner = v_flex()
            .w_full()
            .rounded(inner_radius)
            .border(hairline)
            .border_color(inner_border)
            .overflow_hidden()
            .when(self.fill, |frame| frame.flex_1().min_h_0())
            .map(|frame| {
                if self.gradient {
                    frame.bg(linear_gradient(
                        180.,
                        linear_color_stop(layer.gradient_top, 0.),
                        linear_color_stop(layer.gradient_bottom, 1.),
                    ))
                } else {
                    frame.bg(layer.background)
                }
            })
            .children(self.children);

        div()
            .w_full()
            .when(self.fill, |outer| {
                outer.h_full().min_h_0().flex().flex_col()
            })
            .rounded(self.outer_radius)
            .border(hairline)
            .border_color(outer_border)
            .when(!shadows.is_empty(), |outer| outer.shadow(shadows))
            .child(inner)
    }
}

fn inner_highlight_color(base: Rgba, state: Option<StateKind>, palette: &Palette) -> Rgba {
    let Some(kind) = state else {
        return base;
    };
    if palette.dark {
        let tone = palette.state.tone(kind).mark;
        Rgba { a: 0.16, ..tone }
    } else {
        base
    }
}

/// Top header block inside a [`TextureCard`], padded for title and description.
#[must_use]
pub(crate) fn card_header() -> Div {
    v_flex()
        .w_full()
        .px(space::LG)
        .pt(space::MD)
        .pb(space::SM)
        .gap(space::XXS)
}

/// Primary title line inside [`card_header`].
#[must_use]
pub(crate) fn card_title(title: impl Into<SharedString>, cx: &App) -> Div {
    let palette = Palette::of(cx);
    div()
        .text_size(typography::HEADING.size)
        .line_height(typography::HEADING.line_height)
        .font_weight(typography::HEADING.weight)
        .text_color(palette.text.primary)
        .child(title.into())
}

/// Secondary description line below [`card_title`].
#[must_use]
pub(crate) fn card_description(text: impl Into<SharedString>, cx: &App) -> Div {
    let palette = Palette::of(cx);
    div()
        .text_size(typography::SMALL.size)
        .line_height(typography::SMALL.line_height)
        .font_weight(typography::SMALL.weight)
        .text_color(palette.text.secondary)
        .child(text.into())
}

/// Body container inside a [`TextureCard`].
#[must_use]
pub(crate) fn card_content() -> Div {
    v_flex().w_full().px(space::LG).py(space::MD).gap(space::SM)
}

/// Horizontal footer bar inside a [`TextureCard`], typically below [`etched_separator`].
#[must_use]
pub(crate) fn card_footer() -> Div {
    h_flex()
        .w_full()
        .px(space::LG)
        .py(space::SM)
        .justify_between()
        .items_center()
        .gap(space::SM)
}

/// Two-tone etched separator between sections of a surface.
///
/// Draws a one-point dark seam directly over a one-point highlight, as Cult
/// UI's separator does: a pair of device-pixel lines is too faint to read as
/// a groove.
#[must_use]
pub(crate) fn etched_separator(cx: &App) -> Div {
    let palette = Palette::of(cx);
    v_flex()
        .w_full()
        .flex_none()
        .child(
            div()
                .w_full()
                .h(border::ETCHED_LINE)
                .bg(palette.surface.separator_top),
        )
        .child(
            div()
                .w_full()
                .h(border::ETCHED_LINE)
                .bg(palette.surface.separator_bottom),
        )
}

/// [`etched_separator`] as an element, for views built without the window at
/// hand; it reads the display scale when it is drawn.
#[derive(IntoElement)]
pub(crate) struct EtchedSeparator;

impl RenderOnce for EtchedSeparator {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        etched_separator(cx)
    }
}

/// Vertical two-tone etched separator between side-by-side panes (sidebar rail,
/// Constructor Shelf columns, Settings modal navigation).
#[must_use]
pub(crate) fn etched_separator_vertical(cx: &App) -> Div {
    let palette = Palette::of(cx);
    // The rail is cut into the window's canvas, not into the sidebar's
    // chassis, so its groove reads the same along the whole window.
    h_flex()
        .h_full()
        .flex_none()
        .bg(palette.surface.window.background)
        .child(
            div()
                .h_full()
                .w(border::ETCHED_LINE)
                .bg(palette.surface.separator_top),
        )
        .child(
            div()
                .h_full()
                .w(border::ETCHED_LINE)
                .bg(palette.surface.separator_bottom),
        )
}

/// [`etched_separator_vertical`] as an element.
#[derive(IntoElement)]
pub(crate) struct EtchedSeparatorVertical;

impl RenderOnce for EtchedSeparatorVertical {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        etched_separator_vertical(cx)
    }
}
