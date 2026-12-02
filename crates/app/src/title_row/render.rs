//! The row's frame: background, divider, window dragging and double click.
//!
//! Dragging follows the title bar of the pinned component library: a press
//! that no control took arms a move, and the first motion with the button
//! held starts the system window move. Controls in the row prevent the
//! default on mouse down, so pressing them never moves the window.

use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::TitleRow;
use super::clusters::{self, Left, Right};
use super::layout::{self, LayoutInput, folder_display_name};
use crate::surface::{EtchedSeparator, EtchedSeparatorVertical};
use crate::theme::scale::{border, control, space};
use crate::theme::tokens::Palette;

/// The window width below which the quiet meta text is left out.
const META_MIN_WINDOW: Pixels = px(1020.);

struct DragState {
    should_move: bool,
}

impl Render for DragState {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl RenderOnce for TitleRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = Palette::of(cx);
        let hairline = border::hairline(window.scale_factor());
        let width = window.viewport_size().width;
        let folder = folder_display_name(self.working_directory.as_deref());
        let metrics = layout::compute_layout(LayoutInput {
            window_width: width,
            sidebar_visible: self.sidebar_visible,
            sidebar_width: self.sidebar_width,
            macos: cfg!(target_os = "macos"),
            fullscreen: window.is_fullscreen(),
            has_folder: folder.is_some(),
            right_controls_count: self.actions.len() + self.panel_toggles.len(),
        });
        let left = clusters::left(
            Left {
                sidebar_visible: self.sidebar_visible,
                metrics,
                can_go_back: self.can_go_back,
                can_go_forward: self.can_go_forward,
                on_toggle_sidebar: self.on_toggle_sidebar,
                on_back: self.on_back,
                on_forward: self.on_forward,
            },
            cx,
        );
        let breadcrumb = match self.parent {
            Some(parent) => super::crumb::crumbs(parent, self.title, cx),
            None => clusters::breadcrumb(
                folder,
                self.working_directory.as_deref(),
                self.title,
                metrics,
                cx,
            ),
        };
        let right = clusters::right(
            Right {
                meta: self.meta.filter(|_| width >= META_MIN_WINDOW),
                actions: self.actions,
                panel_toggles: self.panel_toggles,
                show_actions: metrics.show_secondary_actions,
                hairline,
            },
            cx,
        );
        let sidebar = metrics.sidebar_segment_width;
        let content = h_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .gap(space::SM)
            .pr(layout::content_inset(width))
            .window_control_area(WindowControlArea::Drag)
            .map(|content| match sidebar {
                Some(_) => content.pl(layout::content_inset(width)),
                None => content.child(clusters::vertical_rule(hairline, palette)),
            })
            .child(breadcrumb)
            .child(right);
        let row = draggable(window, cx);
        frame(row, sidebar, left, content, palette)
    }
}

/// The row and the seam under it. The vertical rail runs through the seam
/// row, so the sidebar's seam (on the chassis) and the main pane's seam (on
/// the canvas) both end at it and the two meet in a clean cross.
fn frame(
    row: Stateful<Div>,
    sidebar: Option<Pixels>,
    left: Div,
    content: Div,
    palette: &Palette,
) -> Stateful<Div> {
    let row = row
        .w_full()
        .h(control::TITLE_ROW + border::ETCHED_LINE * 2.)
        .flex_none()
        .bg(palette.surface.window.background);
    // Each half's bar carries an id, so a check can hold the two to one
    // height and one seam.
    let line = |id: &'static str, row: Div| {
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(row.id(id).test_support().h(control::TITLE_ROW).flex_none())
            .child(EtchedSeparator)
    };
    match sidebar {
        Some(sidebar) => row
            .child(
                h_flex()
                    .id("title-row-sidebar")
                    .w(sidebar)
                    .h_full()
                    .flex_none()
                    .bg(palette.surface.sidebar.background)
                    .window_control_area(WindowControlArea::Drag)
                    .child(line(
                        "title-bar-sidebar",
                        h_flex().items_center().child(left),
                    ))
                    .child(EtchedSeparatorVertical),
            )
            .child(line("title-bar-main", content)),
        None => row.child(line("title-bar-main", h_flex().child(left).child(content))),
    }
}

fn draggable(window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let drag = window.use_state(cx, |_, _| DragState { should_move: false });
    h_flex()
        .id("title-row")
        .on_double_click(|_, window, _| {
            if cfg!(target_os = "macos") {
                window.titlebar_double_click();
            } else {
                window.zoom_window();
            }
        })
        .on_mouse_down_out(window.listener_for(&drag, |state, _, _, _| {
            state.should_move = false;
        }))
        .on_mouse_down(
            MouseButton::Left,
            window.listener_for(&drag, |state, _, window, _| {
                state.should_move = !window.default_prevented();
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            window.listener_for(&drag, |state, _, _, _| {
                state.should_move = false;
            }),
        )
        .on_mouse_move(
            window.listener_for(&drag, |state, event: &MouseMoveEvent, window, cx| {
                if event.pressed_button != Some(MouseButton::Left) {
                    state.should_move = false;
                    return;
                }
                if state.should_move {
                    state.should_move = false;
                    base::TextSelection::end(window, cx);
                    cx.stop_active_drag(window);
                    window.start_window_move();
                }
            }),
        )
}
