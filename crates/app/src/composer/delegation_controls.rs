//! A steady status and controls for the parent's delegated work.

use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::status_strip;
use crate::conversation::delegation::command::{Notice, Operation};
use crate::conversation::note;
use crate::surface::press::Press;
use crate::surface::texture_button::{Dress, Scale, Tone, adopt_dressed};
use crate::theme::scale::{column, radius, space, typography};
use crate::theme::tokens::{Palette, StateKind};
use crate::thread::delegation::Delegations;
use crate::thread_tab::ThreadTab;
use crate::view::WorkspaceView;

pub(crate) struct Dock {
    pub(crate) element: Div,
    pub(crate) shows_waiting_state: bool,
}

pub(crate) fn render(
    tab: &ThreadTab,
    view: &WorkspaceView,
    cx: &Context<WorkspaceView>,
) -> Option<Dock> {
    let id = &tab.info.id;
    let summary = view.delegation_summary(id);
    let overview = summary
        .and_then(|owner| owner.delegations)
        .unwrap_or_default();
    let copy = tab.copy.borrow();
    let commands = &tab.conversation.delegation_commands;
    let waiting = (!tab.can_stop())
        .then(|| Delegations::waiting_line(overview.unfinished))
        .flatten();
    let can_deliver =
        summary.is_some_and(|owner| copy.delegations.ready_to_deliver(owner, tab.can_stop()));
    let delivering = commands.pending(&Operation::Deliver);
    let stopping = commands.pending(&Operation::Stop);
    let count = if overview.unfinished > 0 {
        view.delegated_stop_count(id)
    } else {
        0
    };
    if waiting.is_none()
        && !can_deliver
        && !delivering
        && count == 0
        && !stopping
        && commands.notice.is_none()
    {
        return None;
    }
    let shows_waiting_state = waiting.is_some() || can_deliver;
    let waiting_for = waiting.as_ref().map(|_| {
        copy.delegations
            .waiting_titles()
            .collect::<Vec<_>>()
            .join(", ")
    });
    let held = can_deliver
        .then(|| copy.delegations.held_wake_label())
        .flatten();
    let may_repeat = can_deliver && overview.resend_may_repeat;
    let reopened = can_deliver && held.is_none() && copy.delegations.has_recovered_results();
    let explanation = if may_repeat {
        Some("Resending may give the harness the results twice.")
    } else {
        held.or(reopened.then_some("Delegated results are waiting after avcode reopened."))
    };
    let label = waiting.clone().or_else(|| {
        can_deliver.then(|| {
            if explanation.is_some() {
                "Results waiting"
            } else {
                "Results ready to deliver"
            }
            .into()
        })
    });
    let stop = (count > 0 || stopping).then(|| stop_button(tab, count, view, cx));
    let deliver = (can_deliver || delivering).then(|| {
        command_button(
            tab,
            view,
            Operation::Deliver,
            if may_repeat {
                "Resend results"
            } else {
                "Deliver results now"
            }
            .into(),
            cx,
        )
    });
    let tone = if waiting.is_some() {
        StateKind::Working
    } else if explanation.is_some() {
        StateKind::Attention
    } else {
        StateKind::Success
    };
    let strip = strip(label, tone, waiting_for, cx);
    Some(Dock {
        shows_waiting_state,
        element: v_flex()
            .w_full()
            .gap(space::XS)
            .child(
                strip
                    .id("delegation-waiting")
                    .test_support()
                    .role(Role::Status)
                    .children(deliver)
                    .children(stop),
            )
            .children(explanation.map(|text| explanation_line(text, cx)))
            .children(
                commands
                    .notice
                    .as_ref()
                    .map(|notice| command_notice(notice, cx)),
            ),
    })
}

/// Why the results wait, under the strip's word: the strip's mark already
/// carries the tone.
fn explanation_line(text: &'static str, cx: &Context<WorkspaceView>) -> Div {
    div()
        .pl(column::NOTE_INDENT)
        .text_size(typography::SMALL.size)
        .line_height(typography::SMALL.line_height)
        .text_color(Palette::of(cx).text.muted)
        .child(text)
}

fn stop_button(
    tab: &ThreadTab,
    count: usize,
    view: &WorkspaceView,
    cx: &Context<WorkspaceView>,
) -> Press<Button> {
    let parent = tab.info.id.clone();
    let control = view.delegation_control(&parent, &Operation::Stop);
    let noun = if count == 1 { "thread" } else { "threads" };
    let unavailable = control.pending || control.unavailable;
    let button = Button::new("stop-delegation-subtree")
        .small()
        .flex_none()
        .label(if control.pending {
            "Requesting stop…".to_owned()
        } else {
            format!("Stop {count} {noun}")
        })
        .tooltip("Stop this thread and its descendants")
        .disabled(unavailable)
        .on_click(cx.listener(move |view, _, window, cx| {
            view.ask_subtree_stop(&parent, count, window, cx);
        }));
    let dress = Dress::new(Tone::Danger, Scale::Small).unavailable(unavailable);
    adopt_dressed("stop-delegation-subtree", button, dress, radius::SM, cx)
}

/// The dock's status: waiting on threads in the working tone, results ready
/// in the success tone, the titles it waits on as its detail.
fn strip(label: Option<String>, tone: StateKind, titles: Option<String>, cx: &App) -> Div {
    let Some(label) = label else {
        return h_flex().w_full();
    };
    status_strip::render(
        status_strip::Strip {
            state: tone,
            word: label.into(),
            elapsed: None,
            detail: titles
                .filter(|titles| !titles.is_empty())
                .map(SharedString::from),
            mark: None,
        },
        cx,
    )
}

fn command_notice(notice: &Notice, cx: &App) -> impl IntoElement {
    let kind = if notice.rejected {
        note::Kind::new("icons/circle-x.svg", StateKind::Failure)
    } else {
        note::Kind::new("icons/info.svg", StateKind::Neutral)
    };
    let line = if notice.rejected {
        note::titled(kind, notice.text.clone(), None, cx)
    } else {
        note::line(kind, notice.text.clone(), cx)
    };
    line.id("delegation-command-notice")
        .test_support()
        .role(if notice.rejected {
            Role::Alert
        } else {
            Role::Status
        })
}

fn command_button(
    tab: &ThreadTab,
    view: &WorkspaceView,
    action: Operation,
    label: String,
    cx: &Context<WorkspaceView>,
) -> Press<Button> {
    let parent = tab.info.id.clone();
    let control = view.delegation_control(&parent, &action);
    let (id, pending, tone) = match action {
        Operation::Deliver => (
            "deliver-delegation-results",
            "Requesting delivery…",
            Tone::Raised,
        ),
        _ => ("stop-delegation-subtree", "Requesting stop…", Tone::Danger),
    };
    let unavailable = control.pending || control.unavailable;
    let button = Button::new(id)
        .small()
        .flex_none()
        .label(if control.pending {
            pending.into()
        } else {
            label
        })
        .disabled(unavailable)
        .on_click(cx.listener(move |view, _, _, cx| {
            view.send_delegation_command(&parent, action.clone(), cx);
        }));
    let dress = Dress::new(tone, Scale::Small).unavailable(unavailable);
    adopt_dressed(id, button, dress, radius::SM, cx)
}
