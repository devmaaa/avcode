//! A selectable literal review cannot count as shown until its parse lands.

use gpui_kit::base::text::{TextView, TextViewState, TextViewStyle};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use crate::permission::scroll::ReviewPaint;

#[derive(IntoElement)]
pub(super) struct Literal {
    pub(super) id: &'static str,
    pub(super) html: SharedString,
    pub(super) well: Hsla,
    pub(super) paint: ReviewPaint,
}

struct Document {
    html: SharedString,
    text: Entity<TextViewState>,
}

impl RenderOnce for Literal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id, cx, |_, cx| Document {
            html: self.html.clone(),
            text: cx.new(|cx| TextViewState::html(&self.html, cx).selectable(true)),
        });
        if state.read(cx).html != self.html {
            state.update(cx, |state, cx| {
                state
                    .text
                    .update(cx, |text, cx| text.set_text(&self.html, cx));
                state.html = self.html.clone();
            });
        }
        let text = &state.read(cx).text;
        if text.read(cx).rendered_text().source() != self.html.as_ref() {
            self.paint.waiting_for_text();
        }
        let colors = cx.theme();
        let style = TextViewStyle::default()
            .with_dark(colors.mode.is_dark())
            .with_foreground(colors.foreground)
            .with_muted_foreground(colors.muted_foreground)
            .with_selection(colors.selection)
            .with_code_background(self.well)
            .with_border(colors.border)
            .with_code_block(StyleRefinement::default().p_0().border_0().bg(self.well));
        TextView::new(text).style(style).w_full()
    }
}
