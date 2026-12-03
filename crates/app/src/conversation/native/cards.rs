//! Native subagents at the point they were started: rows in one child card,
//! each opening the subagent's read-only timeline.

use gpui_kit::component::button::Button;
use gpui_kit::component::{Sizable as _, h_flex};
use gpui_kit::*;

use crate::conversation::child_card::{self, Child};
use crate::conversation::disclosure;
use crate::surface::press::looks;
use crate::surface::texture_button;
use crate::theme::motion;
use crate::theme::scale::space;
use crate::theme::tokens::{Palette, StateKind};
use crate::thread::native::State;

use super::super::row::Row;

pub(in crate::conversation) fn cards(
    row: &Row<'_>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let mut rows = Vec::new();
    let mut attention = None;
    for (id, depth) in row.thread.native.at(row.index) {
        let Some(agent) = row.thread.native.get(id) else {
            continue;
        };
        let state = agent.state();
        if state == State::Waiting {
            attention = Some(StateKind::Attention);
        }
        let key = SharedString::from(format!("native-card-{id}"));
        let focus = window
            .use_keyed_state(key.clone(), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let id = id.clone();
        let tab = row.tab.clone();
        let view = row.view.clone();
        let description = agent.description();
        let gap = agent.gap_description();
        let palette = Palette::of(cx);
        let content = child_card::content(
            Child {
                mark: child_card::NATIVE_MARK,
                title: agent.title.clone().into(),
                state: kind(state),
                state_label: state.label().into(),
                detail: Some(description.clone().into()),
                actions: None,
            },
            cx,
        );
        let button = Button::new(key.clone())
            .w_full()
            .small()
            .h_auto()
            .p_0()
            .track_focus(&focus)
            .accessibility_label(format!(
                "Open {}, {}. {description} {}",
                agent.title,
                state.label(),
                gap.unwrap_or_default()
            ))
            .child(
                child_card::row_frame()
                    .pl(space::MD + space::MD * (*depth).min(4) as f32)
                    .children(gap.map(|text| {
                        crate::conversation::note::line(
                            crate::conversation::note::Kind::new(
                                "icons/triangle-alert.svg",
                                StateKind::Attention,
                            ),
                            text,
                            cx,
                        )
                    }))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_start()
                            .gap(space::SM)
                            .child(div().flex_1().min_w_0().child(content))
                            .child(
                                div()
                                    .flex_none()
                                    .h(crate::theme::scale::control::PILL_HEIGHT)
                                    .flex()
                                    .items_center()
                                    .child(disclosure::mark(
                                        "icons/chevron-right.svg",
                                        palette.text.muted,
                                    )),
                            ),
                    ),
            )
            .on_click(move |_, window, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.open_native(&tab, &id, Some(focus.clone()), window, cx);
                });
            });
        // A row of the child card: the hover fill fades in over a child
        // row's time and the row sinks a little when pressed.
        let look = looks::row(palette, palette.text.secondary);
        rows.push(
            texture_button::adopt_look(key, button, look, motion::CHILD_ROW, px(0.), cx)
                .into_any_element(),
        );
    }
    child_card::group(rows, attention, window, cx).into_any_element()
}

/// The state tone of a native subagent.
pub(crate) const fn kind(state: State) -> StateKind {
    match state {
        State::Working => StateKind::Working,
        State::Waiting | State::Partial => StateKind::Attention,
        State::Failed => StateKind::Failure,
        State::Done => StateKind::Success,
        State::Stopped | State::Interrupted | State::Idle => StateKind::Neutral,
    }
}
