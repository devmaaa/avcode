//! A quiet key cap: the one way avcode shows a keyboard shortcut beside a
//! label, in a button or under an empty state.

use gpui_kit::*;

use crate::theme::scale::{border, control, radius, space, typography};
use crate::theme::tokens::{Palette, shadow};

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
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = Palette::of(cx);
        let cap = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .h(control::KEY_CAP)
            .min_w(control::KEY_CAP_MIN_WIDTH)
            .px(space::XS)
            .rounded(radius::KEY)
            .text_size(typography::KEY.size)
            .font_weight(typography::KEY.weight)
            .line_height(typography::KEY.line_height)
            .whitespace_nowrap();
        let cap = if self.on_accent {
            let ink = palette.text.on_accent;
            cap.bg(ink.alpha(if palette.dark { 0.14 } else { 0.16 }))
                .border(border::STANDARD)
                .border_color(ink.alpha(0.22))
                .text_color(ink.alpha(if palette.dark { 0.85 } else { 0.9 }))
        } else {
            cap.bg(palette.surface.sunken.background)
                .shadow(shadow::key_cap(palette.dark))
                .text_color(palette.text.muted)
        };
        cap.child(self.keys)
    }
}
