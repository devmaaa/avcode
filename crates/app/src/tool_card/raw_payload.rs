use avcode_events::ToolCall;
use gpui_kit::component::v_flex;
use gpui_kit::*;

use crate::theme::scale::{space, typography};
use crate::theme::tokens::Palette;
use crate::{markdown, thread_markdown};

pub(super) fn details(call: &ToolCall, cx: &App) -> Vec<AnyElement> {
    let palette = Palette::of(cx);
    thread_markdown::raw_fields(call)
        .into_iter()
        .filter_map(|(label, text, omitted)| {
            let body = if let Some(text) = text {
                let mut source = String::new();
                thread_markdown::fence(&mut source, "json", text);
                markdown::view(label, &source, None, cx).into_any_element()
            } else {
                div()
                    .child(thread_markdown::raw_omission(omitted?))
                    .into_any_element()
            };
            Some(
                v_flex()
                    .gap(space::XS)
                    .px(space::XS)
                    .text_size(typography::SMALL.size)
                    .text_color(palette.text.muted)
                    .child(label)
                    .child(body)
                    .into_any_element(),
            )
        })
        .collect()
}
