//! The permission review and choices on the Needs you page.

use avcode_events::{Command, PermissionOptionKind, PermissionOutcome};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Entry, WorkspaceView};
use crate::composer::permission_card::target;
use crate::sidebar_status::Status;
use crate::surface::{TextureCard, settling};
use crate::theme::scale::{control, icon, space, typography};
use crate::theme::tokens::Palette;
use crate::thread::questions::DecisionId;
use crate::thread_index::title;
use crate::view::permissions::{Availability, SETTLING_TIME};
use crate::view::sidebar::marks;
use crate::{discovery, permission};

pub(super) fn request_card(
    entry: &Entry,
    width: Pixels,
    view: &WorkspaceView,
    cx: &Context<WorkspaceView>,
) -> impl IntoElement {
    let availability = match (entry.resolved, entry.shown) {
        (true, _) => Availability::Resolved,
        (false, Some(since)) if entry.review.details().is_some() => {
            view.permission_availability(&entry.key, since, cx)
        }
        _ => Availability::Settling,
    };
    let request = &entry.request;
    let card_id = format!("{}-{}", entry.key.thread, request.id.0);
    div()
        .id(SharedString::from(format!("attention-card-{card_id}")))
        .w_full()
        .test_support()
        .child(
            TextureCard::raised().child(
                v_flex()
                    .px(space::MD)
                    .pt(space::XS)
                    .pb(space::MD)
                    .gap(space::XS)
                    .child(card_header(entry, availability, &card_id, cx))
                    // The review's well carries the harness's title when its
                    // details name one; otherwise it stands on its own.
                    .when(
                        entry
                            .review
                            .details()
                            .is_none_or(|details| details.title.is_none()),
                        |card| {
                            card.child(div().pl(icon::XS + space::SM).child(target::harness_title(
                                &permission::visible_controls(&request.title),
                                cx,
                            )))
                        },
                    )
                    .child(review(entry, width, cx))
                    .child(settling(
                        SharedString::from(format!("attention-settle-{card_id}")),
                        h_flex()
                            .pl(icon::XS + space::SM)
                            .pt(space::XS)
                            .flex_wrap()
                            .gap(space::XS)
                            .children(answer_buttons(
                                entry,
                                availability != Availability::Ready,
                                view.attention_answer_focus(&entry.key),
                                cx,
                            )),
                        availability == Availability::Settling && entry.review.details().is_some(),
                        SETTLING_TIME,
                        cx,
                    )),
            ),
        )
}

fn card_header(
    entry: &Entry,
    availability: Availability,
    card_id: &str,
    cx: &Context<WorkspaceView>,
) -> Div {
    let palette = Palette::of(cx);
    let thread = &entry.thread;
    let request = &entry.request;
    let open = thread.info.id.clone();
    let context = thread.working_directory.as_ref().map_or_else(
        || discovery::label(&thread.info.driver).into(),
        |path| {
            format!(
                "{} · {}",
                discovery::label(&thread.info.driver),
                permission::visible_controls(path)
            )
        },
    );
    let request_id = request.id.clone();

    h_flex()
        .h(control::LIST_ROW)
        .gap(space::SM)
        .child(marks::status_mark(
            Status::Waiting,
            format!("attention-status-{card_id}").into(),
            cx,
        ))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(typography::LABEL.size)
                .line_height(typography::LABEL.line_height)
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.text.primary)
                .child(permission::visible_controls(&title(thread)).into_owned()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(typography::SMALL.size)
                .line_height(typography::SMALL.line_height)
                .text_color(palette.text.muted)
                .child(match availability {
                    Availability::Sending => "Sending…".to_owned(),
                    Availability::Resolved => "Already answered".to_owned(),
                    _ => context,
                }),
        )
        .child(
            Button::new("open-request-thread")
                .ghost()
                .small()
                .flex_none()
                .label("Open thread")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_delegated_thread(
                        &open,
                        Some(DecisionId::Permission(request_id.clone())),
                        window,
                        cx,
                    );
                })),
        )
}

fn answer_buttons(
    entry: &Entry,
    disabled: bool,
    focus: Option<&FocusHandle>,
    cx: &Context<WorkspaceView>,
) -> Vec<Button> {
    let request_id = &entry.request.id;
    let primary = entry
        .request
        .options
        .iter()
        .find(|option| option.kind == PermissionOptionKind::AllowOnce)
        .map(|option| &option.id);
    permission::offered_choices(&entry.request.options)
        .filter(|(option, _)| {
            option.kind != PermissionOptionKind::AllowAlways
                || entry
                    .review
                    .details()
                    .is_none_or(|details| details.scope.is_some())
        })
        .enumerate()
        .map(|(index, (option, label))| {
            let thread = entry.key.thread.clone();
            let id = request_id.clone();
            let option_id = option.id.clone();
            let button = Button::new(SharedString::from(format!(
                "answer-{}-{}-{}",
                thread, id.0, option.id.0
            )))
            .label(label)
            .small()
            .disabled(disabled)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.answer_attention_permission(
                    Command::AnswerPermission {
                        thread: thread.clone(),
                        id: id.clone(),
                        outcome: PermissionOutcome::Selected {
                            option: option_id.clone(),
                        },
                        request: None,
                    },
                    window,
                    cx,
                );
            }));
            let button = match focus {
                Some(focus) if primary.map_or(index == 0, |id| id == &option.id) => {
                    button.track_focus(focus)
                }
                _ => button,
            };
            // The same choice looks the same here as on the thread's card.
            match option.kind {
                PermissionOptionKind::AllowOnce => button.primary(),
                PermissionOptionKind::RejectOnce | PermissionOptionKind::RejectAlways => {
                    button.ghost()
                }
                _ => button.outline(),
            }
        })
        .collect()
}

fn review(entry: &Entry, width: Pixels, cx: &Context<WorkspaceView>) -> Div {
    let content = match entry.review.details() {
        Some(details) => target::review(
            details,
            &entry.key.thread,
            &entry.key.permission,
            target::Layout {
                expanded: entry.expanded,
                width,
            },
            cx,
        ),
        None => div()
            .text_size(typography::SMALL.size)
            .child(if entry.review.unavailable() {
                "Couldn’t load the details. Open the thread to review this request."
            } else {
                "Loading permission details…"
            }),
    };
    v_flex()
        .pl(icon::XS + space::SM)
        .gap(space::XS)
        .children(entry.review.owner().map(|owner| {
            div()
                .text_size(typography::SMALL.size)
                .child(format!("Requested by {owner}"))
        }))
        .child(content)
}
