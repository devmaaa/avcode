//! The virtual thread sidebar. Only the rows GPUI asks for are rendered.

use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::WorkspaceView;
use super::shell::Page;
use crate::surface::{EmptyState, EtchedSeparator, EtchedSeparatorVertical, press, texture_button};
use crate::theme;
use crate::theme::scale::{self, control, space};
use crate::theme::tokens::Palette;
use crate::thread_index::Row;

#[path = "sidebar/chrome.rs"]
mod chrome;
#[path = "sidebar/connector.rs"]
mod connector;
#[path = "sidebar/folder_row.rs"]
mod folder_row;
#[path = "sidebar/labels.rs"]
mod labels;
#[path = "sidebar/marks.rs"]
pub(super) mod marks;
#[path = "sidebar/parent_click.rs"]
mod parent_click;
#[path = "sidebar/rows.rs"]
mod rows;
#[path = "sidebar/top.rs"]
mod top;
#[path = "sidebar/way_up.rs"]
mod way_up;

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
        h_flex()
            .id("sidebar")
            .test_support()
            .relative()
            .w(width)
            .h_full()
            .flex_none()
            .bg(palette.surface.sidebar.background)
            .text_color(palette.text.primary)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.sidebar_top(cx))
                    .child(EtchedSeparator)
                    .child(self.sidebar_list(window, cx))
                    .child(self.sidebar_footer(window, cx)),
            )
            .child(EtchedSeparatorVertical)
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

    /// The wall clock now, for times that move by the second while shown
    /// (a running delegated thread's): the same clock the sidebar's clock
    /// reads, so a snapshot's fixed clock holds them too.
    pub(crate) fn seconds_now(&self) -> u64 {
        self.shell.clock.now()
    }

    /// A drawn label moves by the second (a running delegated thread's
    /// time): the window wakes in a second, and not otherwise.
    pub(crate) fn shows_seconds(&self) {
        self.shell.clock.shows_seconds();
    }

    /// A drawn label changes at `at` (milliseconds since the epoch).
    pub(crate) fn label_changes_at(&self, at: u64) {
        self.shell.clock.changes_at(at);
    }

    /// The width of the main pane beside the sidebar.
    pub(crate) fn pane_width(&self, window: &Window) -> Pixels {
        window.viewport_size().width - self.visible_sidebar_width(window)
    }

    fn sidebar_list(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let rows = Rc::clone(&self.shell.rows);
        let count = rows.visible.len();
        let focus = self.shell.focus.clone();
        let sizes = Rc::clone(&rows.sizes);
        let list = base::v_virtual_list(
            cx.entity(),
            "thread-rows",
            sizes,
            move |this, range: std::ops::Range<usize>, window, cx| {
                let now = this.shell.clock.now();
                let cursor = this
                    .shell
                    .cursor
                    .as_ref()
                    .and_then(|key| this.shell.cursor_index(key))
                    .unwrap_or(0);
                let focused = focus.is_focused(window);
                let by_keyboard = window.last_input_was_keyboard();
                range
                    .filter_map(|index| {
                        let row = rows.visible.get(index)?;
                        let pitch = *rows.pitches.get(index)?;
                        let highlighted = rows::Cursor::on(focused && cursor == index, by_keyboard);
                        Some(match row {
                            Row::Folder(folder) => this
                                .folder_row(folder, highlighted, pitch, cx)
                                .into_any_element(),
                            Row::Thread(row) => {
                                let row = rows.threads.get(*row)?;
                                let last = row.depth == 0 || rows.last_sibling(index);
                                this.thread_row(row, (highlighted, last), pitch, now, cx)
                                    .into_any_element()
                            }
                        })
                    })
                    .collect()
            },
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
            .child(self.list_header(window, cx))
            .when(count > 0, |body| {
                // The list fills what is left; its parent must be a flex
                // column, or the virtual list measures zero rows.
                // The list's scroll bar stays in view while it overflows.
                body.child(
                    v_flex()
                        .id("thread-rows-area")
                        .test_support()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(list)
                        .child(div().absolute().inset_0().child(
                            crate::surface::vertical_scrollbar(self.shell.scroll.base_handle(), cx),
                        )),
                )
            })
            .when(
                count == 0 && (self.shell.loaded || !self.list_failed),
                |body| {
                    body.child(
                        div()
                            .px(space::MD)
                            .py(space::SM)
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

/// A quiet square control of the list's header: 24 points with the app's
/// standard 16 point icon, one size for every tool on the line. Its face
/// is painted by [`tool_face`].
pub(super) fn tool(
    id: impl Into<ElementId>,
    label: &'static str,
    path: &'static str,
    cx: &App,
) -> Button {
    let color = Palette::of(cx).text.muted;
    texture_button::clear(Button::new(id), cx)
        .flex_none()
        .size(control::MIN_HIT_AREA)
        .p_0()
        .rounded(scale::radius::SM)
        // The button's own padding would squeeze a flexible glyph.
        .child(press::inked(
            svg()
                .path(path)
                .flex_none()
                .size(scale::icon::SM)
                .text_color(color),
        ))
        .accessibility_label(label)
        .tooltip(label)
}

/// A [`tool`] that is a button on its quiet face, its focus ring shown
/// for keyboard focus only.
pub(super) fn tool_button(
    id: &'static str,
    tool: Button,
    selected: bool,
    cx: &App,
) -> press::Press<Button> {
    texture_button::keyboard_ring(tool_face(id, tool, selected, cx))
}

/// The quiet face under a [`tool`], on while `selected`.
pub(super) fn tool_face<E: IntoElement + 'static>(
    id: &'static str,
    tool: E,
    selected: bool,
    cx: &App,
) -> press::Press<E> {
    texture_button::quiet(id, tool, scale::radius::SM, selected, cx)
}
