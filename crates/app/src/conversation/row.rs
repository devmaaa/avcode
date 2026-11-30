use std::collections::HashSet;

use avcode_events::ThreadId;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::scale::{border, column, radius, space, typography};
use crate::theme::tokens::{Palette, StateKind};
use crate::thread::{Item, Thread};
use crate::view::WorkspaceView;
use crate::{markdown, thread_status, tool_card};

use super::{delegation, disclosure, native, note, turn};

mod activity;
mod permissions;
mod questions;

use permissions::audit_line;

pub(super) struct Row<'a> {
    pub(super) index: usize,
    pub(super) view: &'a WeakEntity<WorkspaceView>,
    pub(super) tab: &'a ThreadId,
    pub(super) thread: &'a Thread,
    pub(super) native: Option<&'a str>,
    pub(super) running: bool,
    pub(super) focused_item: Option<usize>,
    pub(super) working_directory: Option<&'a str>,
    pub(super) hit: Option<&'a (usize, usize, String)>,
}

impl Row<'_> {
    pub(super) fn element(
        &self,
        expanded: &HashSet<usize>,
        activity_open: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let item = &self.thread.items()[self.index];
        let group = self.thread.timeline.group(self.index);
        if group.map_or_else(
            || self.hidden(self.index),
            |group| self.empty_activity(group),
        ) {
            return div().into_any_element();
        }
        let key = ("thread-row", self.index);
        div()
            .id(key)
            .test_support()
            .w_full()
            .child(
                v_flex()
                    .w_full()
                    .max_w(column::WIDTH)
                    .mx_auto()
                    .px(column::GUTTER)
                    .pb(
                        if self.is_note(item)
                            && self
                                .thread
                                .items()
                                .get(self.index + 1)
                                .is_some_and(|next| self.is_note(next))
                        {
                            column::NOTE_GAP
                        } else {
                            column::ROW_GAP
                        },
                    )
                    .when(self.index == 0, |row| row.pt(column::TOP))
                    .when(self.hit.is_some_and(|hit| hit.0 == self.index), |row| {
                        row.bg(Palette::of(cx).control.selected)
                    })
                    .child(window.with_element_namespace(key, |window| {
                        if let Some(group) = group {
                            self.activity(group, expanded, activity_open, window, cx)
                                .into_any_element()
                        } else {
                            self.render(item, expanded.contains(&self.index), window, cx)
                        }
                    })),
            )
            .into_any_element()
    }

    /// Rows avcode writes sit closer together, so a run of them reads as one
    /// group under the row before.
    fn is_note(&self, item: &Item) -> bool {
        match item {
            Item::PermissionMode(_)
            | Item::Permission { .. }
            | Item::Question { .. }
            | Item::QuestionNotice(_)
            | Item::WorkingFolderRebound(_)
            | Item::HarnessSessionReset
            | Item::ToolServerUnavailable
            | Item::ToolServerPermissionAllowed(_)
            | Item::HistoryNotice(_) => true,
            Item::TurnEnd { reason, detail, .. } => {
                turn::ending(*reason, detail.as_deref()).next.is_none()
            }
            _ => false,
        }
    }

    fn render(&self, item: &Item, expanded: bool, window: &mut Window, cx: &mut App) -> AnyElement {
        if !self.thread.native.at(self.index).is_empty() {
            let primary = if self.thread.native.replaces_tool(self.index, item)
                || matches!(item, Item::Subagent { .. })
            {
                None
            } else {
                Some(self.render_item(item, expanded, window, cx))
            };
            let cards = native::cards(self, window, cx);
            return if matches!(item, Item::User { .. } | Item::Engine { .. }) {
                v_flex()
                    .w_full()
                    .gap(space::SM)
                    .children(primary)
                    .child(cards)
            } else {
                v_flex().w_full().child(cards).children(primary)
            }
            .into_any_element();
        }
        self.render_item(item, expanded, window, cx)
    }

    fn render_item(
        &self,
        item: &Item,
        expanded: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        match item {
            Item::Engine { text, source } => {
                delegation::engine_message(self, text, source, expanded, window, cx)
                    .into_any_element()
            }
            Item::Delegation(_) => delegation::cards(
                self,
                &[self.index],
                &HashSet::from_iter(expanded.then_some(self.index)),
                window,
                cx,
            )
            .remove(&self.index)
            .unwrap_or_else(|| div().into_any_element()),
            Item::User { text } => self.user(text, window, cx).into_any_element(),
            Item::Message { text } => self.message(text, window, cx).into_any_element(),
            Item::Thought { text } => self.thought(text, expanded, cx).into_any_element(),
            Item::Tool(call) => v_flex()
                .w_full()
                .child(tool_card::render(
                    tool_card::Call {
                        call,
                        expanded,
                        running: self.running,
                        working_directory: self.working_directory,
                    },
                    self.disclosure(),
                    window,
                    cx,
                ))
                .when(self.native.is_some(), |row| {
                    row.children(
                        self.thread
                            .permissions_changed_by(self.index)
                            .iter()
                            .map(|&item| self.permission(&self.thread.items()[item], cx)),
                    )
                })
                .into_any_element(),
            Item::Question {
                request, outcome, ..
            } => self.question(request, outcome.as_ref(), expanded, cx),
            Item::Permission { .. } => self.permission(item, cx).into_any_element(),
            Item::PermissionMode(mode) => audit_line(mode.line(), true, cx).into_any_element(),
            Item::Plan(steps) => self.plan(steps, expanded, cx).into_any_element(),
            Item::Subagent { .. } => div().into_any_element(),
            Item::QuestionNotice(text) => note::line(
                note::Kind::new("icons/triangle-alert.svg", StateKind::Attention),
                text.clone(),
                cx,
            )
            .id("question-notice")
            .test_support()
            .role(Role::Status)
            .into_any_element(),
            Item::WorkingFolderRebound(path) => note::titled(
                note::Kind::new("icons/folder.svg", StateKind::Neutral),
                "Working folder changed",
                Some(
                    crate::permission::visible_controls(path)
                        .into_owned()
                        .into(),
                ),
                cx,
            )
            .into_any_element(),
            Item::HarnessSessionReset => note::titled(
                note::Kind::new("icons/rotate-cw.svg", StateKind::Attention),
                thread_status::SESSION_RESET,
                None,
                cx,
            )
            .into_any_element(),
            Item::ToolServerUnavailable => note::line(
                note::Kind::new("icons/info.svg", StateKind::Neutral),
                "This harness could not be given avcode’s tools.",
                cx,
            )
            .into_any_element(),
            Item::ToolServerPermissionAllowed(tool) => note::line(
                note::Kind::new("icons/info.svg", StateKind::Neutral),
                format!("Allowed the harness to call {tool}."),
                cx,
            )
            .into_any_element(),
            Item::HistoryNotice(notice) => history_notice(*notice, cx).into_any_element(),
            Item::TurnEnd {
                reason,
                detail,
                stop_origin,
            } => self
                .ending(*reason, detail.as_deref(), *stop_origin, cx)
                .into_any_element(),
        }
    }

    fn user(&self, text: &str, window: &mut Window, cx: &mut App) -> Div {
        let palette = Palette::of(cx);
        let hairline = border::hairline(window.scale_factor());
        let time = self.thread.timeline.time(self.index).map(turn::time_label);
        v_flex()
            .gap(space::SM)
            .children(time.map(|label| {
                h_flex()
                    .gap(space::SM)
                    .items_center()
                    .text_size(typography::SMALL.size)
                    .line_height(typography::SMALL.line_height)
                    .text_color(palette.text.muted)
                    .child(div().h(hairline).flex_1().bg(palette.surface.divider))
                    .child(label)
            }))
            .child(
                h_flex()
                    .group("message-actions")
                    .w_full()
                    .gap(space::XS)
                    .items_start()
                    .justify_end()
                    .child(self.copy_button(window, cx))
                    .child(
                        div()
                            .id("user-bubble")
                            .test_support()
                            .max_w(column::BUBBLE)
                            .min_w_0()
                            .px(space::MD)
                            .py(space::SM)
                            .bg(palette.surface.raised.background)
                            .border(hairline)
                            .border_color(palette.surface.raised.border_inner)
                            .rounded(radius::LG)
                            .child(markdown::message(
                                markdown::Message {
                                    text,
                                    opening: "",
                                    user: true,
                                    streaming: false,
                                    hit: self.hit_in_message(),
                                    root: self.working_directory,
                                },
                                window,
                                cx,
                            )),
                    ),
            )
    }

    fn message(&self, text: &str, window: &mut Window, cx: &mut App) -> Div {
        let streaming = self.running && self.index + 1 == self.thread.items().len();
        let (opening, text) = self.thread.answers.display_parts(self.index, text);
        h_flex()
            .group("message-actions")
            .w_full()
            .gap(space::XS)
            .items_start()
            .child(
                div()
                    .id("answer-body")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .child(markdown::message(
                        markdown::Message {
                            text,
                            opening,
                            user: false,
                            streaming,
                            hit: self.hit_in_message(),
                            root: self.working_directory,
                        },
                        window,
                        cx,
                    )),
            )
            .child(self.copy_button(window, cx))
    }

    fn hit_in_message(&self) -> Option<(usize, &str)> {
        self.hit
            .filter(|hit| hit.0 == self.index)
            .map(|(_, ordinal, query)| (*ordinal, query.as_str()))
    }

    fn thought(&self, text: &str, expanded: bool, cx: &App) -> Div {
        v_flex()
            .w_full()
            .items_start()
            .child(disclosure::line(
                self.disclosure(),
                expanded,
                None,
                "Reasoning",
                cx,
            ))
            .when(expanded, |area| {
                area.child(
                    note::body(cx)
                        .pl(column::NOTE_INDENT)
                        .pb(space::XS)
                        .child(text.to_owned()),
                )
            })
    }

    fn plan(&self, steps: &[avcode_events::PlanEntry], expanded: bool, cx: &App) -> Div {
        let done = steps
            .iter()
            .filter(|s| s.status == avcode_events::PlanEntryStatus::Completed)
            .count();
        v_flex()
            .w_full()
            .items_start()
            .child(disclosure::line(
                self.disclosure(),
                expanded,
                None,
                format!("Plan · {done} of {} done", steps.len()),
                cx,
            ))
            .when(expanded, |plan| {
                plan.child(thread_status::plan(steps, cx).w_full())
            })
    }

    fn ending(
        &self,
        reason: avcode_events::StopReason,
        detail: Option<&str>,
        origin: Option<avcode_events::StopOrigin>,
        cx: &App,
    ) -> Div {
        if let Some(label) = origin.and_then(turn::stop_origin_label) {
            return note::line(thread_status::end_kind(reason, false), label, cx);
        }
        let end = turn::ending(reason, detail);
        if end.next.is_none() {
            return thread_status::end(reason, detail, cx);
        }
        let view = self.view.clone();
        let tab = self.tab.clone();
        let index = self.index;
        let kind = thread_status::end_kind(reason, end.error);
        v_flex()
            .w_full()
            .items_start()
            .gap(space::XS)
            .child(note::titled(
                kind,
                end.title,
                end.detail
                    .map(|detail| SharedString::from(detail.to_owned())),
                cx,
            ))
            .children(end.next.map(|next| {
                Button::new(("edit-prompt", index))
                    .outline()
                    .small()
                    .ml(column::NOTE_INDENT)
                    .label(next)
                    .on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.edit_turn_prompt(&tab, index, window, cx);
                        });
                    })
            }))
    }

    pub(super) fn disclosure(&self) -> Button {
        let view = self.view.clone();
        let tab = self.tab.clone();
        let index = self.index;
        let native = self.native.map(str::to_owned);
        Button::new(("disclose", index))
            .ghost()
            .small()
            .justify_start()
            .on_click(move |_, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    if let Some(id) = &native {
                        this.toggle_native_item(&tab, id, index, false, cx);
                    } else {
                        this.toggle_item(&tab, index, cx);
                    }
                });
            })
    }

    fn copy_button(&self, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        let view = self.view.clone();
        let tab = self.tab.clone();
        let index = self.index;
        let native = self.native.map(str::to_owned);
        let focus = window
            .use_keyed_state(("copy-focus", index), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        div()
            .id(("show-copy", index))
            .opacity(0.)
            .group_hover("message-actions", |style| style.opacity(1.))
            .when(focus.is_focused(window), |style| style.opacity(1.))
            .child(
                Button::new(("copy-message", index))
                    .ghost()
                    .small()
                    .track_focus(&focus)
                    .icon(Icon::default().path("icons/copy.svg"))
                    .text_color(Palette::of(cx).text.muted)
                    .accessibility_label("Copy message as Markdown")
                    .tooltip("Copy message as Markdown")
                    .on_click(move |_, _, cx| {
                        let _ = view.update(cx, |view, cx| {
                            if let Some(id) = &native {
                                view.copy_native_answer(&tab, id, index, cx);
                            } else if !view.copy_answer(&tab, index, cx) {
                                view.copy_message(&tab, index, cx);
                            }
                        });
                    }),
            )
    }
}

fn history_notice(notice: crate::thread::replay::HistoryNotice, cx: &App) -> impl IntoElement {
    note::line(
        note::Kind::new("icons/info.svg", StateKind::Neutral),
        notice.text(),
        cx,
    )
    .id("history-notice")
    .test_support()
}
