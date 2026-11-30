//! A quiet key cap: the one way avcode shows a keyboard shortcut beside a
//! label, in a button or under an empty state.

use gpui_kit::*;

use crate::theme::scale::{border, control, radius, space, typography};
use crate::theme::tokens::Palette;

/// One shortcut drawn as a small framed cap, such as `⌘N` or `↵`.
///
/// The cap carries no role: the control it belongs to names the shortcut in
/// its tooltip, so assistive technology hears it once.
#[derive(Debug, IntoElement)]
pub(crate) struct KeyCap {
    keys: SharedString,
    on_accent: bool,
}

impl KeyCap {
    /// A cap showing `keys`, for example `"⌘N"`.
    #[must_use]
    pub(crate) fn new(keys: impl Into<SharedString>) -> Self {
        Self {
            keys: keys.into(),
            on_accent: false,
        }
    }

    /// Draw the cap on an accent fill, inside a primary button.
    #[must_use]
    pub(crate) fn on_accent(mut self) -> Self {
        self.on_accent = true;
        self
    }
}

impl RenderOnce for KeyCap {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = Palette::of(cx);
        let (text, frame) = if self.on_accent {
            (palette.text.on_accent, palette.text.on_accent.alpha(0.45))
        } else {
            (palette.text.muted, palette.surface.divider)
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .h(control::KEY_CAP)
            .px(space::XS)
            .rounded(radius::XS)
            .border(border::hairline(window.scale_factor()))
            .border_color(frame)
            .text_size(typography::SMALL.size)
            .line_height(typography::SMALL.line_height)
            .text_color(text)
            .whitespace_nowrap()
            .child(self.keys)
    }
}
