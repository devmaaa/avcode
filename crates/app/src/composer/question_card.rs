//! The question request card by the composer, one of the permission card's
//! family: the same frame, header, state pill, rhythm and action row, with
//! the questions as fields between.

use avcode_events::{QuestionId, QuestionRequest, ThreadId};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::composer::permission_card::state_pill;
use crate::permission::visible_controls;
use crate::surface::{EtchedSeparator, IconButton, KeyCap, TextureCard, appear, settling};
use crate::theme::scale::{border, column, control, icon, radius, space, typography};
use crate::theme::tokens::{Palette, StateKind};
use crate::view::permissions::SETTLING_TIME;
use crate::view::{WorkspaceView, questions::form::Field};

mod field;

pub(crate) struct Card<'a> {
    pub(crate) key: (&'a ThreadId, &'a QuestionId),
    pub(crate) focus: &'a FocusHandle,
    pub(crate) asker: &'static str,
    pub(crate) request: &'a QuestionRequest,
    pub(crate) owner: Option<&'a str>,
    pub(crate) count: usize,
    pub(crate) page: usize,
    pub(crate) step: usize,
    pub(crate) fields: &'a [Field],
    pub(crate) actions: &'a [FocusHandle; 2],
    pub(crate) sending: bool,
    pub(crate) editable: bool,
    pub(crate) ready: bool,
    pub(crate) complete: bool,
    pub(crate) notice: Option<&'static str>,
    pub(crate) height: Pixels,
    pub(crate) focused: Option<FocusHandle>,
}

pub(crate) fn render(card: &Card<'_>, cx: &Context<WorkspaceView>) -> AnyElement {
    let palette = Palette::of(cx);
    let (steps, available) = field_layout(card.request, card.height);
    let key = SharedString::from(format!("{}-{}", card.key.0, card.key.1.0));
    let frame = div()
        .id("question-decision")
        .test_support()
        .role(Role::Group)
        .aria_label("Pending question request")
        .track_focus(card.focus)
        .tab_stop(true)
        .w_full()
        .rounded(radius::LG + border::EMPHASIS)
        .border(border::EMPHASIS)
        .border_color(transparent_black())
        .focus_visible(|card| card.border_color(palette.accent.focus_ring))
        .child(
            div().id(key.clone()).child(
                TextureCard::raised()
                    .state_border(StateKind::Attention)
                    .child(header(card, cx))
                    .child(EtchedSeparator)
                    .child(body(card, steps, available, cx))
                    .children(card.notice.map(|notice| {
                        div()
                            .px(column::CARD_INSET)
                            .text_size(typography::SMALL.size)
                            .text_color(palette.state.attention.foreground)
                            .child(notice)
                    }))
                    .child(actions(card, steps, cx)),
            ),
        );
    appear(
        SharedString::from(format!("question-appear-{key}")),
        div().w_full().child(frame),
    )
    .into_any_element()
}

pub(crate) fn field_layout(request: &QuestionRequest, height: Pixels) -> (bool, Pixels) {
    let available = column::OUTPUT_MAX.min(height * 0.38);
    let estimate = request
        .questions
        .iter()
        .map(field::estimated_height)
        .sum::<Pixels>();
    (
        request.questions.len() > 1 && estimate > available - space::SM,
        available,
    )
}

/// The place of a closed question until the next request arrives: one
/// quiet line, the same as an answered permission request.
pub(crate) fn resolved(cx: &App) -> AnyElement {
    let palette = Palette::of(cx);
    h_flex()
        .id("question-decision")
        .test_support()
        .role(Role::Status)
        .aria_label("Question closed")
        .w_full()
        .min_h(control::BUTTON_SM)
        .px(space::MD)
        .gap(space::SM)
        .text_size(typography::SMALL.size)
        .line_height(typography::SMALL.line_height)
        .text_color(palette.text.muted)
        .child(
            svg()
                .path("icons/check.svg")
                .size(icon::XS)
                .flex_none()
                .text_color(palette.text.muted),
        )
        .child("Question closed")
        .into_any_element()
}

/// The owner comes first, above any title supplied by the harness.
fn header(card: &Card<'_>, cx: &Context<WorkspaceView>) -> Div {
    let palette = Palette::of(cx);
    let asker = card.asker;
    let owner = card.owner.map_or_else(
        || format!("Question from {asker}"),
        |owner| format!("Asked by subagent {}", visible_controls(owner)),
    );
    h_flex()
        .w_full()
        .min_h(control::BUTTON_MD)
        .px(space::MD)
        .py(space::XS)
        .gap(space::SM)
        .child(
            svg()
                .path("icons/message-circle-question-mark.svg")
                .size(icon::SM)
                .flex_none()
                .text_color(palette.state.attention.mark),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_size(typography::LABEL.size)
                        .line_height(typography::LABEL.line_height)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.text.primary)
                        .id("question-owner")
                        .test_support()
                        .role(Role::Label)
                        .aria_label(owner.clone())
                        .child(owner),
                )
                .children(card.request.title.as_deref().map(|title| {
                    let title = visible_controls(title).into_owned();
                    div()
                        .truncate()
                        .text_size(typography::SMALL.size)
                        .line_height(typography::SMALL.line_height)
                        .text_color(palette.text.muted)
                        .id("question-title")
                        .test_support()
                        .role(Role::Label)
                        .aria_label(title.clone())
                        .child(title)
                })),
        )
        .when(card.count > 1, |header| header.child(pager(card, cx)))
        .child(state_pill(card.sending))
}

fn pager(card: &Card<'_>, cx: &Context<WorkspaceView>) -> Div {
    h_flex()
        .gap(space::XXS)
        .flex_none()
        .child(
            IconButton::new(
                "permission-prev",
                "icons/chevron-left.svg",
                "Previous request",
            )
            .compact()
            .on_click(cx.listener(|view, _, _, cx| view.step_permission(true, cx))),
        )
        .child(
            div()
                .text_size(typography::SMALL.size)
                .text_color(Palette::of(cx).text.secondary)
                .child(format!("{} of {}", card.page + 1, card.count)),
        )
        .child(
            IconButton::new("permission-next", "icons/chevron-right.svg", "Next request")
                .compact()
                .on_click(cx.listener(|view, _, _, cx| view.step_permission(false, cx))),
        )
}

fn body(
    card: &Card<'_>,
    steps: bool,
    height: Pixels,
    cx: &Context<WorkspaceView>,
) -> Stateful<Div> {
    v_flex()
        .id(("question-fields", if steps { card.step } else { 0 }))
        .max_h(height)
        .overflow_y_scroll()
        .px(column::CARD_INSET)
        .pt(column::CARD_INSET)
        .gap(space::SM)
        .children(
            card.request
                .questions
                .iter()
                .zip(card.fields)
                .enumerate()
                .filter(|(index, _)| !steps || *index == card.step)
                .map(|(index, (question, field))| field::render(card, index, question, field, cx)),
        )
}

/// The permission card's action row: the primary choice first, the
/// stepper beside it when the questions take turns, the refusal apart at the
/// far end.
fn actions(card: &Card<'_>, steps: bool, cx: &Context<WorkspaceView>) -> AnyElement {
    let locked = !card.ready || !card.editable;
    let row = h_flex()
        .flex_wrap()
        .w_full()
        .px(column::CARD_INSET)
        .py(column::CARD_INSET)
        .gap(space::XS)
        .child(send_button(card, false, locked || !card.complete, cx))
        .when(steps, |row| {
            row.child(
                h_flex()
                    .flex_none()
                    .gap(space::XXS)
                    .child(step_button(card, true, cx))
                    .child(
                        div()
                            .text_size(typography::SMALL.size)
                            .text_color(Palette::of(cx).text.secondary)
                            .child(format!(
                                "Question {} of {}",
                                card.step + 1,
                                card.fields.len()
                            )),
                    )
                    .child(step_button(card, false, cx)),
            )
        })
        .child(div().ml_auto().child(send_button(card, true, locked, cx)));
    settling(
        SharedString::from(format!("question-settle-{}-{}", card.key.0, card.key.1.0)),
        row,
        !card.ready && !card.sending,
        SETTLING_TIME,
        cx,
    )
}

fn send_button(
    card: &Card<'_>,
    decline: bool,
    disabled: bool,
    cx: &Context<WorkspaceView>,
) -> Button {
    let (thread, id) = (card.key.0.clone(), card.key.1.clone());
    let button = Button::new(if decline {
        "question-decline"
    } else {
        "question-send"
    })
    .small()
    .track_focus(&card.actions[usize::from(decline)])
    .disabled(disabled)
    .label(if decline { "Decline" } else { "Send answer" })
    .on_click(cx.listener(move |view, _, _, cx| view.submit_question((&thread, &id), decline, cx)));
    if decline {
        button.ghost()
    } else {
        button
            .primary()
            .tooltip("Send answer · ⌘↩")
            .child(if disabled {
                KeyCap::new("⌘↩")
            } else {
                KeyCap::new("⌘↩").on_accent()
            })
    }
}

fn step_button(card: &Card<'_>, back: bool, cx: &Context<WorkspaceView>) -> IconButton {
    let (thread, id) = (card.key.0.clone(), card.key.1.clone());
    let (element, icon, label, limit) = if back {
        (
            "question-step-back",
            "icons/chevron-left.svg",
            "Previous question",
            card.step == 0,
        )
    } else {
        (
            "question-step-next",
            "icons/chevron-right.svg",
            "Next question",
            card.step + 1 >= card.fields.len(),
        )
    };
    IconButton::new(element, icon, label)
        .compact()
        .disabled(limit)
        .on_click(cx.listener(move |view, _, window, cx| {
            view.step_question((&thread, &id), back, window, cx);
        }))
}
