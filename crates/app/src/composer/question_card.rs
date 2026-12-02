//! The question request card by the composer, one of the permission card's
//! family: the same frame, header, state pill, rhythm and action row, with
//! the questions as fields between.

use avcode_events::{QuestionId, QuestionRequest, ThreadId};
use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::composer::permission_card::state_pill;
use crate::permission::visible_label;
use crate::surface::press::Press;
use crate::surface::texture_button::{self, Dress, Scale, Tone};
use crate::surface::{EtchedSeparator, IconButton, KeyCap, TextureCard, appear, settling};
use crate::theme::scale::{border, column, control, dock, icon, radius, space, typography};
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
    pub(crate) field_room: Pixels,
    pub(crate) focused: Option<FocusHandle>,
    /// The card is the Decision Deck's front card: it stands on the deck's
    /// sheet and its header carries the tuck control.
    pub(crate) deck: bool,
    pub(crate) key_caps: bool,
}

pub(crate) fn render(card: &Card<'_>, cx: &Context<WorkspaceView>) -> AnyElement {
    let palette = Palette::of(cx);
    let (steps, available) = field_layout(card.request, card.field_room);
    let key = SharedString::from(format!("{}-{}", card.key.0, card.key.1.0));
    let notice = || {
        div().children(card.notice.map(|notice| {
            div()
                .px(column::CARD_INSET)
                .text_size(typography::SMALL.size)
                .text_color(palette.state.attention.foreground)
                .child(notice)
        }))
    };
    let parts = || -> Vec<AnyElement> {
        vec![
            header(card, cx).into_any_element(),
            EtchedSeparator.into_any_element(),
            body(card, steps, available, cx).into_any_element(),
            notice().into_any_element(),
            actions(card, steps, cx).into_any_element(),
        ]
    };
    let frame = div()
        .id("question-decision")
        .test_support()
        .role(Role::Group)
        .aria_label("Pending question request")
        .track_focus(card.focus)
        .tab_stop(true);
    let frame = if card.deck {
        crate::composer::deck_view::decision(
            frame,
            v_flex().child(header(card, cx)).child(EtchedSeparator),
            body(card, steps, available, cx),
            v_flex().child(notice()).child(actions(card, steps, cx)),
            cx,
        )
    } else {
        frame
            .w_full()
            .rounded(radius::LG + border::EMPHASIS)
            .border(border::EMPHASIS)
            .border_color(transparent_black())
            .focus_visible(|card| card.border_color(palette.accent.focus_ring))
            .child(
                div().id(key.clone()).child(
                    TextureCard::raised()
                        .state_border(StateKind::Attention)
                        .children(parts()),
                ),
            )
    };
    appear(
        SharedString::from(format!("question-appear-{key}")),
        v_flex().w_full().min_h_0().child(frame),
    )
    .into_any_element()
}

pub(crate) fn field_layout(request: &QuestionRequest, available: Pixels) -> (bool, Pixels) {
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

/// Only the app’s caption and navigation are pinned outside the question body.
fn header(card: &Card<'_>, cx: &Context<WorkspaceView>) -> Div {
    let palette = Palette::of(cx);
    let caption = format!("Question from {}", card.asker);
    let caption_id = if card.owner.is_some() {
        "question-heading"
    } else {
        "question-owner"
    };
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
            div()
                .flex_1()
                .min_w_0()
                .text_size(typography::LABEL.size)
                .line_height(typography::LABEL.line_height)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.text.primary)
                .id(caption_id)
                .test_support()
                .role(Role::Label)
                .aria_label(caption.clone())
                .child(caption),
        )
        .when(card.count > 1, |header| header.child(pager(card, cx)))
        .children(state_pill(card.sending))
        .when(card.deck, |header| {
            header.child(crate::composer::deck_view::tuck_button(cx))
        })
}

/// What the question's peek strip says behind the front card.
pub(crate) fn peek_text(tab: &crate::thread_tab::ThreadTab, id: &QuestionId) -> Option<String> {
    tab.decisions
        .position(&crate::thread::questions::DecisionId::Question(id.clone()))?;
    Some("Answer a question?".into())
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
            .keyboard_focus()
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
                .keyboard_focus()
                .on_click(cx.listener(|view, _, _, cx| view.step_permission(false, cx))),
        )
}

fn request_context(card: &Card<'_>, cx: &App) -> impl IntoElement {
    let labels = card
        .owner
        .map(|owner| {
            (
                "question-owner",
                format!("Asked by subagent {}", visible_label(owner)),
            )
        })
        .into_iter()
        .chain(
            card.request
                .title
                .as_ref()
                .map(|title| ("question-title", visible_label(title).into_owned())),
        );
    v_flex().gap(space::XXS).children(labels.map(|(id, label)| {
        div()
            .w_full()
            .min_w_0()
            .text_size(typography::SMALL.size)
            .line_height(typography::SMALL.line_height)
            .text_color(Palette::of(cx).text.muted)
            .id(id)
            .test_support()
            .role(Role::Label)
            .aria_label(label.clone())
            .child(label)
    }))
}

fn body(
    card: &Card<'_>,
    steps: bool,
    height: Pixels,
    cx: &Context<WorkspaceView>,
) -> impl IntoElement {
    let fields = v_flex()
        .id(("question-fields", if steps { card.step } else { 0 }))
        .when(!card.deck, |fields| fields.max_h(height))
        .overflow_y_scroll()
        .px(column::CARD_INSET)
        .pr(column::CARD_INSET + space::XS)
        .pt(column::CARD_INSET)
        .gap(space::SM)
        .children(
            (card.owner.is_some() || card.request.title.is_some())
                .then(|| request_context(card, cx)),
        )
        .children(
            card.request
                .questions
                .iter()
                .zip(card.fields)
                .enumerate()
                .filter(|(index, _)| !steps || *index == card.step)
                .map(|(index, (question, field))| field::render(card, index, question, field, cx)),
        );
    Fields {
        fields,
        key: SharedString::from(format!(
            "question-scroll-{}-{}-{}",
            card.key.0, card.key.1.0, card.step
        )),
    }
}

#[derive(IntoElement)]
struct Fields {
    fields: Stateful<Div>,
    key: SharedString,
}

impl RenderOnce for Fields {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let scroll = window
            .use_keyed_state(self.key, cx, |_, _| ScrollHandle::new())
            .read(cx)
            .clone();
        crate::composer::deck_view::body(self.fields, "question-scrollbox", &scroll, None, cx)
    }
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
) -> Press<Button> {
    let (thread, id) = (card.key.0.clone(), card.key.1.clone());
    let element = if decline {
        "question-decline"
    } else {
        "question-send"
    };
    let tone = if decline { Tone::Danger } else { Tone::Primary };
    let button =
        super::permission_card::actions::action_size(Button::new(element), tone, card.key_caps, cx)
            .track_focus(&card.actions[usize::from(decline)])
            .disabled(disabled)
            .label(if decline { "Decline" } else { "Send answer" })
            .on_click(cx.listener(move |view, event, _, cx| {
                if crate::composer::accept_answer_click(event) {
                    view.submit_question((&thread, &id), decline, cx);
                }
            }));
    let button = if decline {
        button
    } else {
        button
            .tooltip("Send answer · ⌘↩")
            .when(card.key_caps, |button| {
                button.child(if disabled {
                    KeyCap::new("⌘↩")
                } else {
                    KeyCap::new("⌘↩").on_accent()
                })
            })
    };
    // A settling choice keeps its own colours (the row's strength says
    // "not yet"), as the permission card's do; one that cannot act dims.
    let settling = !card.ready && !card.sending;
    let dress = Dress::new(tone, Scale::Regular).dimmed(disabled && !settling, dock::DISABLED);
    texture_button::adopt_dressed(element, button, dress, radius::SM, cx).disabled(disabled)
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
