//! The question request card on the Needs you page.

use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use super::WorkspaceView;
use crate::surface::TextureCard;
use crate::surface::texture_button::{Tone, adopt};
use crate::theme::scale::{control, icon, radius, space, typography};
use crate::theme::tokens::Palette;
use crate::thread::questions::DecisionId;
use crate::thread_index::title;

pub(super) fn question_card(
    summary: &avcode_events::ThreadSummary,
    question: &avcode_events::PendingQuestionSummary,
    view: &WorkspaceView,
    cx: &Context<WorkspaceView>,
) -> impl IntoElement {
    let (thread, id) = (summary.info.id.clone(), question.id.clone());
    let palette = Palette::of(cx);
    let key = SharedString::from(format!("attention-question-{thread}-{}", id.0));
    let text = view.attention_question_text(&thread, question);
    let open = cx.listener(move |view, _, window, cx| {
        view.open_delegated_thread(&thread, Some(DecisionId::Question(id.clone())), window, cx);
    });
    // The same frame and header as a permission request on this page.
    div().id(key).test_support().child(
        TextureCard::raised().child(
            v_flex()
                .px(space::MD)
                .pt(space::XS)
                .pb(space::MD)
                .gap(space::XS)
                .child(
                    h_flex()
                        .h(control::LIST_ROW)
                        .gap(space::SM)
                        .child(
                            svg()
                                .path("icons/message-circle-question-mark.svg")
                                .size(icon::XS)
                                .flex_none()
                                .text_color(palette.state.attention.mark),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(typography::LABEL.size)
                                .line_height(typography::LABEL.line_height)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(palette.text.primary)
                                .child(title(summary)),
                        )
                        .child(adopt(
                            "attention-open-question",
                            Button::new("attention-open-question")
                                .small()
                                .flex_none()
                                .label("Open thread")
                                .tooltip("Answer in the thread")
                                .on_click(open),
                            Tone::Ghost,
                            radius::SM,
                            cx,
                        )),
                )
                .child(
                    div()
                        .id("attention-question-text")
                        .test_support()
                        .pl(icon::XS + space::SM)
                        .aria_label(text.clone())
                        .text_size(typography::LABEL.size)
                        .line_height(typography::LABEL.line_height)
                        .text_color(palette.text.primary)
                        .whitespace_normal()
                        .child(text),
                ),
        ),
    )
}
