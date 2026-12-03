//! The permission review and choices on the Needs you page.

use avcode_events::{Command, PermissionOptionKind, PermissionOutcome};
use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Entry, WorkspaceView};
use crate::composer::deck::fit::{self, Fit};
use crate::composer::permission_card::target;
use crate::composer::reviewed_value::Exact;
use crate::permission::allow_rule::{Blocked, Presentation, Presented};
use crate::permission::subject::Review;
use crate::permission::value::ValueLine;
use crate::sidebar_status::Status;
use crate::surface::press::Press;
use crate::surface::texture_button::{self, Dress, Scale, Tone};
use crate::surface::{TextureCard, settling};
use crate::theme::scale::{control, icon, radius, space, typography};
use crate::theme::tokens::Palette;
use crate::thread::questions::DecisionId;
use crate::thread_index::title;
use crate::view::permissions::{Availability, SETTLING_TIME, placement};
use crate::view::sidebar::marks;
use crate::{discovery, permission};

pub(super) fn request_card(
    entry: &Entry,
    width: Pixels,
    view: &WorkspaceView,
    cx: &Context<WorkspaceView>,
) -> impl IntoElement {
    // Refusing works while the details load or after they failed; the
    // permission rule keeps the allowing choices off until then.
    let availability = match (entry.resolved, entry.shown.get()) {
        (true, _) => Availability::Resolved,
        (false, Some(since)) => view.permission_availability(&entry.key, since, cx),
        _ => Availability::Settling,
    };
    let facts = if entry.resolved {
        entry.last_review.borrow().clone()
    } else {
        let facts = view.attention_review(&entry.key);
        entry.last_review.replace(facts.clone());
        facts
    };
    let (review, presented, scroll_pending) = review(entry, facts.as_deref(), width, view, cx);
    let blocked = facts.as_ref().map_or(Some(Blocked::CallUnknown), |review| {
        review.blocked(presented, cx.background_executor().now())
    });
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
                        facts
                            .as_ref()
                            .is_none_or(|review| review.details.title.is_none()),
                        |card| card.child(request_title(&request.title, &card_id, cx)),
                    )
                    .child(review)
                    .children(
                        (!entry.resolved
                            && view.attention_tab(&entry.key).is_some_and(|tab| {
                                tab.permission_read_failed(&entry.key.permission)
                            }))
                        .then(|| {
                            WorkspaceView::permission_retry_button(
                                &entry.key.thread,
                                &entry.key.permission,
                                cx,
                            )
                        }),
                    )
                    .child(
                        v_flex()
                            .h(typography::SMALL.line_height * 2.)
                            .overflow_hidden()
                            .children(target::changed_line(presented, cx))
                            .children(
                                blocked
                                    .filter(|why| facts.is_some() && why.display_inline())
                                    .map(|blocked| {
                                        target::blocked_line(
                                            target::reason(blocked, scroll_pending),
                                            cx,
                                        )
                                    }),
                            ),
                    )
                    .child(settling(
                        SharedString::from(format!("attention-settle-{card_id}")),
                        div().on_children_prepainted(choice_placement(entry)).child(
                            h_flex()
                                .pl(icon::XS + space::SM)
                                .pt(space::XS)
                                .flex_wrap()
                                .gap(space::XS)
                                .children(answer_buttons(
                                    entry,
                                    (availability, blocked.is_some(), presented),
                                    facts
                                        .as_ref()
                                        .is_some_and(|review| review.details.scope.is_some()),
                                    view.attention_answer_focus(&entry.key),
                                    cx,
                                )),
                        ),
                        availability == Availability::Settling,
                        SETTLING_TIME,
                        cx,
                    )),
            ),
        )
}

/// The harness's title for a request whose details are not shown: a
/// reviewed value with its own Exact control.
fn request_title(title: &str, card_id: &str, cx: &App) -> Div {
    let title = ValueLine::new().words("Harness title · ").value(title);
    div()
        .pl(icon::XS + space::SM)
        .text_size(typography::STAMP.size)
        .line_height(typography::STAMP.line_height)
        .text_color(Palette::of(cx).text.muted)
        .child(Exact::new(format!("attention-title-{card_id}"), title))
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
    // The thread's title and working folder are reviewed values.
    let harness = ValueLine::new().words(discovery::label(&thread.info.driver));
    let context = match &thread.working_directory {
        Some(path) => harness.words(" · ").value(path),
        None => harness,
    };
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
                .child(Exact::new(
                    format!("attention-thread-{card_id}"),
                    ValueLine::of(&title(thread)),
                )),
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
                    Availability::Sending => "Sending…".into_any_element(),
                    Availability::Resolved => "Already answered".into_any_element(),
                    _ => Exact::new(format!("attention-folder-{card_id}"), context)
                        .into_any_element(),
                }),
        )
        .child(texture_button::adopt(
            "open-request-thread",
            Button::new("open-request-thread")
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
            Tone::Ghost,
            radius::SM,
            cx,
        ))
}

fn answer_buttons(
    entry: &Entry,
    (availability, blocked, presented): (Availability, bool, Option<Presented>),
    has_grant: bool,
    focus: Option<&FocusHandle>,
    cx: &Context<WorkspaceView>,
) -> Vec<Press<Button>> {
    let unavailable = matches!(availability, Availability::Sending | Availability::Resolved);
    // A settling choice keeps its own colours (the row's strength says
    // "not yet"), as on the thread's card; one that cannot act dims.
    let dim = unavailable;
    let request_id = &entry.request.id;
    let primary = entry
        .request
        .options
        .iter()
        .find(|option| option.kind == PermissionOptionKind::AllowOnce)
        .map(|option| &option.id);
    permission::offered_choices(&entry.request.options)
        .filter(|(option, _)| option.kind != PermissionOptionKind::AllowAlways || has_grant)
        .enumerate()
        .map(|(index, (option, label))| {
            // A choice the permission rule blocks takes no input.
            let allowing = matches!(
                option.kind,
                PermissionOptionKind::AllowOnce | PermissionOptionKind::AllowAlways
            );
            let disabled =
                unavailable || (allowing && (availability != Availability::Ready || blocked));
            let dim = dim || (disabled && availability != Availability::Settling);
            let thread = entry.key.thread.clone();
            let id = request_id.clone();
            let option_id = option.id.clone();
            let element = SharedString::from(format!("answer-{}-{}-{}", thread, id.0, option.id.0));
            let button = Button::new(element.clone())
                .label(label)
                .when(option.kind == PermissionOptionKind::AllowAlways, |button| {
                    button.tooltip(permission::GRANT_REVIEW_HINT)
                })
                .small()
                .disabled(disabled)
                .on_click(cx.listener(move |this, event, window, cx| {
                    if !crate::composer::accept_answer_click(event) {
                        return;
                    }
                    this.answer_attention_permission(
                        Command::AnswerPermission {
                            thread: thread.clone(),
                            id: id.clone(),
                            outcome: PermissionOutcome::Selected {
                                option: option_id.clone(),
                            },
                            request: None,
                            reviewed_through: None,
                        },
                        presented,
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
            let tone = match option.kind {
                PermissionOptionKind::AllowOnce => Tone::Primary,
                PermissionOptionKind::RejectOnce | PermissionOptionKind::RejectAlways => {
                    Tone::Danger
                }
                _ => Tone::Raised,
            };
            let dress = Dress::new(tone, Scale::Small).unavailable(dim);
            texture_button::adopt_dressed(element, button, dress, radius::SM, cx).disabled(disabled)
        })
        .collect()
}

/// Draws material from the shared review and records the version shown.
fn review(
    entry: &Entry,
    review: Option<&Review>,
    width: Pixels,
    view: &WorkspaceView,
    cx: &Context<WorkspaceView>,
) -> (Div, Option<Presented>, bool) {
    let (content, presented, scroll_pending) = match review {
        Some(review) => {
            let paint = permission::scroll::ReviewPaint::default();
            let scroll = entry.review_scroll.open(review.source_version());
            let scroll_pending = !scroll.exposure().shown;
            let target::Drawn { body, form, toggle } = target::review(
                &review.details,
                &entry.key.thread,
                &entry.key.permission,
                target::Layout {
                    expanded: entry.expanded,
                    scroll: scroll.clone(),
                    width,
                    place: target::Place::NeedsYou,
                    paint: paint.clone(),
                },
                cx,
            );
            let whole = form != Fit::Line;
            let fits = whole && !scroll_pending;
            let presentation = Presentation::new(whole, fits && entry.review_visible.get());
            let presented = review.present(
                entry.presented.get(),
                presentation,
                cx.background_executor().now(),
            );
            if presented.is_some() {
                entry.presented.set(presented);
            }
            (
                div()
                    .on_children_prepainted(track_review(entry, scroll, paint))
                    .child(body.children(toggle)),
                presented,
                scroll_pending,
            )
        }
        None => {
            entry.presented.set(None);
            entry.review_visible.set(false);
            (
                div().text_size(typography::SMALL.size).child(
                    if view.attention_review_loading(&entry.key) {
                        "Loading permission details…"
                    } else {
                        "Open the thread to review this request."
                    },
                ),
                None,
                false,
            )
        }
    };
    let review = v_flex()
        .pl(icon::XS + space::SM)
        .gap(space::XS)
        .child(content);
    (review, presented, scroll_pending)
}

fn track_review(
    entry: &Entry,
    scroll: permission::scroll::OpenReview,
    paint: permission::scroll::ReviewPaint,
) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
    let drawn = entry.presented.clone();
    let visible = entry.review_visible.clone();
    move |children, window, cx| {
        let exposure = scroll.exposure();
        let shortened = paint.shortened() || exposure.shortened;
        let all_visible = !shortened
            && exposure.shown
            && children
                .first()
                .is_some_and(|bounds| fit::inside(*bounds, window.content_mask().bounds));
        let shown = drawn.get();
        let updated = shown.map(|drawn| {
            let next = drawn.with_review(!shortened, all_visible, cx.background_executor().now());
            if let Some(since) = exposure.since
                && next.ready_at().is_some_and(|at| at < since + SETTLING_TIME)
            {
                next.moved(since)
            } else {
                next
            }
        });
        if visible.replace(all_visible) != all_visible || updated != shown {
            drawn.set(updated);
            window.request_animation_frame();
        }
    }
}

fn choice_placement(
    entry: &Entry,
) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
    let shown = entry.presented.clone();
    let since = entry.shown.clone();
    placement::track(entry.answer_bounds.clone(), move |now| {
        let started = since.get().is_some_and(|time| time != now);
        if started {
            since.set(Some(now));
        }
        placement::restart(shown.get(), now, |moved| shown.set(Some(moved))) || started
    })
}
