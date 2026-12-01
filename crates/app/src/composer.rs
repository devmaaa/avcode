use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::conversation::note;
use crate::conversation::turn::{self, State};
use crate::surface::{TextureCard, appear, banner};
use crate::theme::scale::{column, control, space, typography};
use crate::theme::tokens::{Palette, StateKind};
use crate::thread_tab::ThreadTab;
use crate::view::WorkspaceView;

pub(crate) mod delegation_controls;
pub(crate) mod drafts;
pub(crate) mod editors;
pub(crate) mod permission_card;
pub(crate) mod question_card;
pub(crate) mod recall;
pub(crate) mod search_bar;
pub(crate) mod status_strip;
pub(crate) mod submission;

pub(crate) struct Controls {
    pub(crate) action: Button,
    pub(crate) mode: AnyElement,
    pub(crate) model: Option<SharedString>,
    pub(crate) ready: bool,
    pub(crate) notice: Option<SharedString>,
    pub(crate) retry_save: bool,
    pub(crate) delegation: Option<delegation_controls::Dock>,
    pub(crate) permission: Option<AnyElement>,
}

pub(crate) fn render(
    tab: &ThreadTab,
    input: &Entity<TextareaState>,
    controls: Controls,
    cx: &Context<WorkspaceView>,
) -> impl IntoElement {
    let delegation_status = controls
        .delegation
        .as_ref()
        .is_some_and(|dock| dock.shows_waiting_state);
    let show_turn_state = tab.can_stop() || !tab.copy.borrow().items().is_empty();
    let delegation_status = delegation_status && !tab.stopping() && !tab.sending();
    let detached = !tab.list.is_following_tail() && !tab.copy.borrow().items().is_empty();
    v_flex()
        .w_full()
        .max_w(column::WIDTH)
        .mx_auto()
        .px(column::GUTTER)
        .pt(space::XS)
        .pb(space::MD)
        .gap(space::SM)
        .when(
            show_turn_state && (!delegation_status || detached),
            |dock| dock.child(state_line(tab, detached, delegation_status, cx)),
        )
        .children(controls.notice.map(|notice| {
            let key = SharedString::from(format!("composer-notice-{}-{notice}", tab.info.id));
            let message = note::titled(
                note::Kind::new("icons/circle-x.svg", StateKind::Failure),
                notice,
                None,
                cx,
            );
            let retry = controls.retry_save.then(|| {
                Button::new("retry-thread-save")
                    .outline()
                    .small()
                    .flex_none()
                    .label("Try again")
                    .tooltip("Save this turn again")
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.retry_after_save_failure(window, cx);
                    }))
                    .into_any_element()
            });
            let line = banner(message, retry);
            appear(key, line)
        }))
        .children(controls.delegation.map(|dock| dock.element))
        .children(controls.permission)
        .child(
            div().id("composer-editor").test_support().child(
                TextureCard::raised()
                    .child(
                        div().px(space::XS).pt(space::XS).child(
                            Textarea::new(input)
                                .appearance(false)
                                .aria_label("Message")
                                .disabled(!controls.ready),
                        ),
                    )
                    .child(
                        h_flex()
                            .items_end()
                            .px(column::CARD_INSET)
                            .pb(column::CARD_INSET)
                            .justify_between()
                            .gap(space::SM)
                            .child(controls.mode)
                            .children(controls.model.map(|model| model_label(model, cx)))
                            .children(limit_note(input.read(cx).text().len(), cx))
                            .child(controls.action.small().flex_none()),
                    ),
            ),
        )
}

/// The size limit, shown only when the draft comes near it.
fn limit_note(bytes: usize, cx: &App) -> Option<Div> {
    let share = bytes as f32 / submission::MAX_BYTES as f32;
    if share < column::LIMIT_NOTE_SHARE {
        return None;
    }
    let tone = Palette::of(cx).state.tone(if submission::too_long(bytes) {
        StateKind::Failure
    } else {
        StateKind::Attention
    });
    Some(
        div()
            .ml_auto()
            .min_h(control::BUTTON_SM)
            .flex()
            .items_center()
            .text_size(typography::SMALL.size)
            .text_color(tone.foreground)
            .child(format!(
                "{} of {} KiB",
                bytes.div_ceil(1024),
                submission::MAX_BYTES / 1024
            )),
    )
}

fn state_line(
    tab: &ThreadTab,
    detached: bool,
    delegation_status: bool,
    cx: &Context<WorkspaceView>,
) -> impl IntoElement {
    let copy = tab.copy.borrow();
    let running = tab.running();
    let elapsed = tab.display_elapsed();
    tab.conversation
        .drawn_elapsed_second
        .set(elapsed.map(|elapsed| elapsed / 1000));
    let state = if tab.failed_to_save() {
        State::SaveFailed
    } else if tab.stopping() {
        State::Stopping
    } else if tab.sending() {
        State::Sending
    } else {
        State::new(
            running,
            tab.stopping(),
            copy.pending_decision_count(),
            elapsed,
        )
    };
    let kind = match state {
        State::Stopping | State::SaveFailed => StateKind::Attention,
        State::Working | State::Sending => StateKind::Working,
        _ => StateKind::Neutral,
    };
    let detail = (state == State::Working)
        .then(|| copy.active_step())
        .flatten()
        .map(|step| SharedString::from(step.to_owned()))
        .or_else(|| state.waiting_detail().map(SharedString::from));
    let strip = if delegation_status {
        h_flex().w_full().min_h(control::BUTTON_SM)
    } else {
        status_strip::render(
            status_strip::Strip {
                state: kind,
                word: state.label().into(),
                elapsed: elapsed.map(|elapsed| turn::elapsed_label(elapsed).into()),
                detail,
                mark: matches!(state, State::Waiting(_)).then_some("icons/circle-pause.svg"),
            },
            cx,
        )
    };
    strip
        .id("turn-state")
        .test_support()
        .role(Role::Status)
        .when(detached, |line| {
            line.child(
                Button::new("jump-latest")
                    .ghost()
                    .small()
                    .flex_none()
                    .ml_auto()
                    .icon(Icon::default().path("icons/arrow-down.svg"))
                    .label(if tab.conversation.new_reply.get() {
                        "New reply"
                    } else {
                        "Latest"
                    })
                    .tooltip("Go to latest message · ⌘End")
                    .on_click(cx.listener(|view, _, _, cx| view.latest_reply(cx))),
            )
        })
}

fn model_label(model: SharedString, cx: &App) -> impl IntoElement {
    div()
        .id("thread-model")
        .test_support()
        .min_w_0()
        .truncate()
        .text_size(typography::SMALL.size)
        .text_color(Palette::of(cx).text.muted)
        .child(model)
}
