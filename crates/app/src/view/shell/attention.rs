//! One place to see every waiting permission request and question.

mod question;
mod request;
mod reviews;

use std::rc::Rc;

use avcode_events::{PendingQuestionSummary, ThreadSummary};
use gpui_kit::component::button::Button;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Page, WorkspaceView, attention_order::Entry};
use crate::surface::EmptyState;
use crate::surface::texture_button::{self, Tone};
use crate::theme;
use crate::theme::scale::{border, control, icon, radius, space, typography};
use crate::theme::tokens::Palette;
use crate::thread::questions::DecisionId;
use crate::view::permissions::DecisionKey;

use self::{question::question_card, request::request_card};

impl WorkspaceView {
    pub(in crate::view) fn attention_page(
        &self,
        width: Pixels,
        scale: f32,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let palette = Palette::of(cx);
        let review_width = width.min(theme::COLUMN)
            - (space::LG + space::MD) * 2.
            - icon::XS
            - space::SM
            - border::hairline(scale) * 4.;
        let items = &self.shell.attention.cards;
        let mut questions: Vec<_> = self
            .shell
            .summaries
            .values()
            .flat_map(|thread| {
                thread
                    .pending_questions
                    .iter()
                    .map(move |question| (thread, question))
            })
            .collect();
        questions.sort_by_key(|(thread, question)| {
            (thread.created_at_ms, &thread.info.id, question.seq)
        });
        let decisions = viewport_keys(items, &questions);
        let observe =
            reviews::observe_viewport(self.shell.attention.viewport.clone(), decisions, cx);
        let count = items.iter().filter(|entry| !entry.resolved).count() + questions.len();
        v_flex().flex_1().h_full().min_w_0().child(
            div()
                .id("attention-requests")
                .test_support()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    v_flex()
                        .on_children_prepainted(observe)
                        .w_full()
                        .max_w(theme::COLUMN)
                        .mx_auto()
                        .px(space::LG)
                        .pt(space::SM)
                        .pb(space::LG)
                        .gap(space::SM)
                        .child(
                            h_flex()
                                .h(control::LIST_ROW)
                                .gap(space::SM)
                                .text_size(typography::SMALL.size)
                                .line_height(typography::SMALL.line_height)
                                .text_color(palette.text.muted)
                                .child(div().flex_1().child(match count {
                                    0 => String::new(),
                                    1 => "1 request waiting".to_owned(),
                                    count => format!("{count} requests waiting"),
                                }))
                                .child(texture_button::adopt(
                                    "back-to-threads",
                                    Button::new("back-to-threads")
                                        .small()
                                        .label("Back to threads")
                                        .track_focus(&self.shell.attention_focus)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_page(Page::Threads, window, cx);
                                        })),
                                    Tone::Ghost,
                                    radius::SM,
                                    cx,
                                )),
                        )
                        .when(count == 0, |page| {
                            page.child(
                                div().pt(space::XL).flex().justify_center().child(
                                    EmptyState::new("Nothing needs you")
                                        .detail(
                                            "Permission requests and questions from every thread \
                                             gather here, oldest first.",
                                        )
                                        .hint("⌘⇧J", "Open the next request when one arrives"),
                                ),
                            )
                        })
                        .children(
                            items
                                .iter()
                                .map(|entry| request_card(entry, review_width, self, cx)),
                        )
                        .children(
                            questions.into_iter().map(|(thread, question)| {
                                question_card(thread, question, self, cx)
                            }),
                        ),
                ),
        )
    }
}

fn viewport_keys(
    permissions: &[Entry],
    questions: &[(&Rc<ThreadSummary>, &PendingQuestionSummary)],
) -> Vec<Option<DecisionKey>> {
    permissions
        .iter()
        .map(|entry| {
            (!entry.resolved).then(|| DecisionKey {
                thread: entry.key.thread.clone(),
                id: DecisionId::Permission(entry.key.permission.clone()),
            })
        })
        .chain(questions.iter().map(|(thread, question)| {
            Some(DecisionKey {
                thread: thread.info.id.clone(),
                id: DecisionId::Question(question.id.clone()),
            })
        }))
        .collect()
}
