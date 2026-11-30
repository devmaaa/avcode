//! Semantic status pill pairing a visual mark with accessible text.
//!
//! Use [`StatusPill`] for turn status, tool call outcomes, harness availability
//! and attention counters. Never convey status by color alone: every pill pairs
//! a dot or SVG icon with a concise label.

use gpui_kit::component::h_flex;
use gpui_kit::*;

use crate::theme::scale::{border, control, icon, radius, space, typography};
use crate::theme::tokens::{Palette, StateKind};

/// Compact semantic badge with tinted background, hairline border, mark and label.
#[derive(Debug, IntoElement)]
pub(crate) struct StatusPill {
    kind: StateKind,
    label: SharedString,
    icon_path: Option<&'static str>,
}

impl StatusPill {
    /// Create a status pill with a semantic [`StateKind`] and text label.
    ///
    /// Uses a default geometric dot mark unless [`Self::icon`] is specified.
    #[must_use]
    pub(crate) fn new(kind: StateKind, label: impl Into<SharedString>) -> Self {
        Self {
            kind,
            label: label.into(),
            icon_path: None,
        }
    }

    /// Replace the default dot mark with a monochrome SVG icon (rendered at `14px`).
    #[must_use]
    pub(crate) fn icon(mut self, path: &'static str) -> Self {
        self.icon_path = Some(path);
        self
    }

    /// Default icon path matching each semantic [`StateKind`].
    #[must_use]
    pub(crate) const fn default_icon(kind: StateKind) -> &'static str {
        match kind {
            StateKind::Working => "icons/loader-circle.svg",
            StateKind::Attention => "icons/triangle-alert.svg",
            StateKind::Success => "icons/circle-check.svg",
            StateKind::Failure => "icons/circle-x.svg",
            StateKind::Neutral => "icons/info.svg",
        }
    }
}

impl RenderOnce for StatusPill {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = Palette::of(cx);
        let tone = palette.state.tone(self.kind);
        let hairline = border::hairline(window.scale_factor());

        let mark = match self.icon_path {
            Some(path) => svg()
                .path(path)
                .size(icon::XS)
                .flex_none()
                .text_color(tone.mark)
                .into_any_element(),
            None => div()
                .flex_none()
                .size(icon::DOT)
                .rounded(radius::PILL)
                .bg(tone.mark)
                .into_any_element(),
        };

        h_flex()
            .flex_none()
            .h(control::PILL_HEIGHT)
            .px(space::SM)
            .gap(space::XS)
            .items_center()
            .rounded(radius::PILL)
            .bg(tone.background)
            .border(hairline)
            .border_color(tone.border)
            .child(mark)
            .child(
                div()
                    .text_size(typography::SMALL.size)
                    .line_height(typography::SMALL.line_height)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(tone.foreground)
                    .whitespace_nowrap()
                    .child(self.label),
            )
    }
}
