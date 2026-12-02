use std::collections::HashSet;

use avcode_events::ThreadId;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::surface::texture_button::{self, Tone};
use crate::theme::scale::{border, bubble, column, radius, space, typography};
use crate::theme::tokens::{Palette, StateKind};
use crate::thread::{Item, Thread};
use crate::view::WorkspaceView;
use crate::{markdown, thread_status};

use super::{delegation, disclosure, native, note, turn};

mod activity;
mod ending;
mod permissions;
mod questions;
mod reply;
mod strip;
mod tool_review;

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
    pub(super) hit: Option<&'a super::search::Occurrence>,
    /// Who answers, for the line above a reply; none in a subagent's view.
    pub(super) reply: Option<&'a super::Reply>,
    pub(super) tool_review: &'a crate::thread::tool_review::ToolReview,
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
        let key = (
            "thread-row",
            self.thread
                .item_seq(self.index)
                .map_or(self.index, |seq| seq.0 as usize),
        );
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
                        if self.thread.timeline.group(self.index + 1).is_some()
                            && !self.is_note(item)
                        {
                            strip::ABOVE
                        } else if self.is_note(item)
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
                    .when(self.hit.is_some_and(|hit| hit.item == self.index), |row| {
                        row.bg(Palette::of(cx).control.selected)
                    })
                    .child(window.with_element_namespace(key, |window| {
                        if let Some(group) = group {
                            self.activity(group, expanded, activity_open, window, cx)
                                .into_any_element()
                        } else {
                            self.reveal_anchor(
                                self.index,
                                self.render(item, expanded.contains(&self.index), window, cx),
                            )
                        }
                    })),
            )
            .into_any_element()
    }

    fn reveal_anchor(&self, index: usize, element: AnyElement) -> AnyElement {
        if self.focused_item == Some(index) {
            crate::view::reveal_anchor(self.view, self.tab, index, element)
        } else {
            element
        }
    }

    fn session_reset(&self, cx: &App) -> Div {
        let notice = thread_status::session_reset(self.after_rebind());
        note::titled(
            note::Kind::new("icons/rotate-cw.svg", StateKind::Attention),
            notice.title,
            Some(notice.detail.into()),
            cx,
        )
    }

    /// Whether this row directly follows a change of working folder.
    fn after_rebind(&self) -> bool {
        self.index
            .checked_sub(1)
            .and_then(|previous| self.thread.items().get(previous))
            .is_some_and(|item| matches!(item, Item::WorkingFolderRebound(_)))
    }

    /// Rows avcode writes sit closer together, so a run of them reads as one
    /// group under the row before.
    fn is_note(&self, item: &Item) -> bool {
        match item {
            Item::PermissionMode(_)
            | Item::Permission { .. }
            | Item::Question { .. }
            | Item::QuestionNotice(_)
            | Item::EngineNotice(_)
            | Item::WorkingFolderRebound(_)
            | Item::HarnessSessionReset
            | Item::ToolServerUnavailable
            | Item::ToolServerPermissionAllowed(_)
            | Item::PermissionsDeclined(_)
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
            Item::Message { text } if text.is_empty() => div().into_any_element(),
            Item::Message { text } => self.message(text, window, cx).into_any_element(),
            Item::Thought { text } => self
                .disclosed_text("Reasoning", text, expanded, cx)
                .into_any_element(),
            Item::WithdrawnMessage { text } => self
                .disclosed_text("Withdrawn answer", text, expanded, cx)
                .into_any_element(),
            Item::Tool(call) => self.tool(call, expanded, window, cx),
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
            Item::HarnessSessionReset => self.session_reset(cx).into_any_element(),
            Item::EngineNotice(text) => note::line(
                note::Kind::new("icons/triangle-alert.svg", StateKind::Attention),
                text.clone(),
                cx,
            )
            .id("engine-notice")
            .test_support()
            .role(Role::Status)
            .into_any_element(),
            Item::ToolServerUnavailable => note::line(
                note::Kind::new("icons/info.svg", StateKind::Neutral),
                crate::thread_markdown::TOOL_SERVER_UNAVAILABLE,
                cx,
            )
            .into_any_element(),
            Item::ToolServerPermissionAllowed(tool) => note::line(
                note::Kind::new("icons/info.svg", StateKind::Neutral),
                crate::thread_markdown::tool_server_allowed(tool),
                cx,
            )
            .into_any_element(),
            Item::PermissionsDeclined(count) => note::line(
                note::Kind::new("icons/triangle-alert.svg", StateKind::Attention),
                crate::permission::declined_at_limit(*count),
                cx,
            )
            .id("permissions-declined")
            .test_support()
            .role(Role::Status)
            .into_any_element(),
            Item::HistoryNotice(notice) => history_notice(*notice, cx).into_any_element(),
            Item::TurnEnd {
                reason,
                failure,
                detail,
                stop_origin,
            } => self
                .ending(*reason, (*failure, detail.as_deref()), *stop_origin, cx)
                .into_any_element(),
        }
    }

    fn user(&self, text: &str, window: &mut Window, cx: &mut App) -> Div {
        let palette = Palette::of(cx);
        let hairline = border::hairline(window.scale_factor());
        let time = self
            .thread
            .timeline
            .rule(self.index)
            .map(|(before, at)| turn::rule_label(before, at));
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
                            .px(bubble::PAD_X)
                            .py(bubble::PAD_Y)
                            .bg(palette.surface.sidebar.background)
                            .border(border::STANDARD)
                            .border_color(palette.surface.edge_soft)
                            .rounded(bubble::RADIUS)
                            .rounded_br(bubble::TAIL)
                            .child(markdown::message(
                                markdown::Message {
                                    text,
                                    opening: "",
                                    user: true,
                                    streaming: false,
                                    hit: self.hit_in_message(),
                                    root: self.working_directory,
                                    revision: 0,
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
        let meta = self
            .reply
            .zip(self.thread.reply_metadata(self.index))
            .map(|(reply, metadata)| reply::meta(reply, metadata, cx));
        let body = h_flex()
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
                            revision: self.thread.text_revision(self.index),
                        },
                        window,
                        cx,
                    )),
            )
            .child(self.copy_button(window, cx));
        v_flex().w_full().gap(reply::GAP).children(meta).child(body)
    }

    fn hit_in_message(&self) -> Option<markdown::Hit<'_>> {
        self.hit
            .filter(|hit| hit.item == self.index)
            .map(|hit| markdown::Hit {
                part: hit.part,
                ordinal: hit.ordinal,
                query: &hit.query,
            })
    }

    fn disclosed_text(&self, label: &'static str, text: &str, expanded: bool, cx: &App) -> Div {
        v_flex()
            .w_full()
            .items_start()
            .child(disclosure::pressed(
                ("disclose", self.index),
                disclosure::line(self.disclosure(), expanded, None, label, cx),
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
            .child(disclosure::pressed(
                ("disclose", self.index),
                disclosure::line(
                    self.disclosure(),
                    expanded,
                    None,
                    format!("Plan · {done} of {} done", steps.len()),
                    cx,
                ),
                cx,
            ))
            .when(expanded, |plan| {
                plan.child(thread_status::plan(steps, cx).w_full())
            })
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
            .child(texture_button::adopt(
                ("copy-message-face", index),
                Button::new(("copy-message", index))
                    .small()
                    .track_focus(&focus)
                    .icon(Icon::default().path("icons/copy.svg"))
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
                Tone::Ghost,
                radius::SM,
                cx,
            ))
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
