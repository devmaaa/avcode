//! The virtual thread sidebar. Only the rows GPUI asks for are rendered.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::WorkspaceView;
use super::shell::Page;
use crate::surface::{EmptyState, IconButton};
use crate::theme;
use crate::theme::scale::{border, control, space, typography};
use crate::theme::tokens::Palette;
use crate::thread_index::Row;

#[path = "sidebar/chrome.rs"]
mod chrome;
#[path = "sidebar/labels.rs"]
mod labels;
#[path = "sidebar/marks.rs"]
pub(super) mod marks;
#[path = "sidebar/rows.rs"]
mod rows;

#[derive(Clone, Copy)]
pub(super) struct SidebarResize;

struct ResizePreview;

impl Render for ResizePreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl WorkspaceView {
    pub(super) fn sidebar(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let width = self.visible_sidebar_width(window);
        let palette = Palette::of(cx);
        let ring = palette.accent.focus_ring;
        v_flex()
            .id("sidebar")
            .test_support()
            .relative()
            .w(width)
            .h_full()
            .flex_none()
            .bg(palette.surface.sidebar.background)
            .text_color(palette.text.primary)
            .border_r(border::hairline(window.scale_factor()))
            .border_color(palette.surface.divider)
            .child(self.sidebar_list(cx))
            .child(self.sidebar_footer(window, cx))
            .child(
                div()
                    .id("sidebar-resize")
                    .test_support()
                    .absolute()
                    .top_0()
                    .right_0()
                    .h_full()
                    .w(theme::SIDEBAR_GRAB)
                    .cursor_col_resize()
                    .hover(move |style| style.bg(ring))
                    .on_drag(SidebarResize, |_, _, _, cx| cx.new(|_| ResizePreview))
                    .on_drag_move(cx.listener(
                        |this, event: &DragMoveEvent<SidebarResize>, window, cx| {
                            this.resize_sidebar(event.event.position.x, window, cx);
                        },
                    ))
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.finish_sidebar_resize(cx);
                        }),
                    ),
            )
    }

    pub(super) fn visible_sidebar_width(&self, window: &Window) -> Pixels {
        let prefs = &self.shell.preferences.value;
        if prefs.sidebar_visible {
            theme::sidebar_width(
                self.shell.resize_width.or(prefs.sidebar_width),
                window.viewport_size().width,
            )
        } else {
            px(0.)
        }
    }

    fn sidebar_list(&self, cx: &Context<Self>) -> impl IntoElement {
        let rows = Rc::clone(&self.shell.rows);
        let count = rows.visible.len();
        let focus = self.shell.focus.clone();
        let list = uniform_list(
            "thread-rows",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                let now = this.shell.now;
                let cursor = this
                    .shell
                    .cursor
                    .as_ref()
                    .and_then(|key| this.shell.cursor_index(key))
                    .unwrap_or(0);
                let focused = focus.is_focused(window);
                range
                    .filter_map(|index| {
                        let row = rows.visible.get(index)?;
                        let highlighted = focused && cursor == index;
                        Some(match row {
                            Row::Folder(folder) => this
                                .folder_row(folder, highlighted, window, cx)
                                .into_any_element(),
                            Row::Thread(row) => this
                                .thread_row(rows.threads.get(*row)?, highlighted, now, window, cx)
                                .into_any_element(),
                        })
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.shell.scroll)
        .flex_1()
        .min_h_0()
        .w_full();
        v_flex()
            .id("thread-sidebar")
            .test_support()
            .track_focus(&self.shell.focus)
            .tab_stop(true)
            .role(Role::Tree)
            .aria_label("Threads")
            .flex_1()
            .min_h_0()
            .px(space::SM)
            .child(self.list_header(cx))
            .when(count > 0, |body| body.child(list))
            .when(
                count == 0 && (self.shell.loaded || !self.list_failed),
                |body| {
                    body.child(
                        div()
                            .px(space::SM)
                            .py(space::XS)
                            .child(if !self.shell.loaded {
                                EmptyState::new("Loading…").compact()
                            } else if self.shell.page == Page::Archived {
                                EmptyState::new("No archived threads")
                                    .detail("Threads you archive rest here, out of the list.")
                                    .hint("⌘⇧E", "Archive the open thread")
                                    .compact()
                            } else {
                                EmptyState::new("No threads yet")
                                    .detail("Each conversation with an agent is a thread.")
                                    .hint("⌘N", "New thread")
                                    .compact()
                            }),
                    )
                },
            )
    }
}

impl WorkspaceView {
    /// The one line above the list: what the list shows, how many threads it
    /// holds, and the new-thread button the title row does not have.
    fn list_header(&self, cx: &Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let count = self.shell.rows.threads.len();
        h_flex()
            .h(control::LIST_ROW)
            .flex_none()
            .pl(space::SM)
            .pr(space::XXS)
            .gap(space::SM)
            .text_size(typography::SMALL.size)
            .line_height(typography::SMALL.line_height)
            .text_color(palette.text.muted)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(
                if self.shell.page == Page::Archived {
                    "Archived threads"
                } else {
                    "Threads"
                },
            ))
            .children((count > 0).then(|| div().child(count.to_string())))
            .child(div().flex_1())
            .child(
                IconButton::new("new-thread", "icons/square-pen.svg", "New thread · ⌘N")
                    .compact()
                    .track_focus(&self.new_thread_focus)
                    .expanded(self.new_thread.draft.is_some())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_new_thread(None, window, cx);
                    })),
            )
    }
}

pub(super) fn tool(id: impl Into<ElementId>, label: &'static str, path: &'static str) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .flex_none()
        .size(control::ICON_BUTTON)
        .icon(Icon::default().path(path))
        .accessibility_label(label)
        .tooltip(label)
}
