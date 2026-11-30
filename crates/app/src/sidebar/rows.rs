//! Folder and thread rows used by the virtual sidebar: one dense line each.
//!
//! A thread row is the status mark slot, the title on one line, the pin and
//! missing-folder marks, and the time. The harness, the mode and the folder
//! state are in the tooltip and the accessible label. The row menu takes the
//! time's place while the row is hovered or selected.

use gpui_kit::component::h_flex;
use gpui_kit::component::label::Label;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::labels::{folder_label, thread_label, thread_tooltip};
use super::{Page, WorkspaceView, marks};
use crate::sidebar_status::Status;
use crate::surface::IconButton;
use crate::theme::scale::{border, control, icon, radius, space, typography};
use crate::theme::tokens::Palette;
use crate::thread_index::{FolderRow, ThreadRow, recency};

/// Group name that reveals a row's quiet actions while it is hovered.
const ROW_GROUP: &str = "sidebar-row";

/// How a row shows the selection and the keyboard cursor.
#[derive(Clone, Copy)]
struct Emphasis {
    selected: bool,
    focused: bool,
}

impl Emphasis {
    /// The rounded line inside a row: the selected fill, the focus ring, or a
    /// hover fill.
    fn surface(self, palette: &Palette, hairline: Pixels) -> Div {
        let hover = palette.control.hover;
        let (fill, width, edge) = if self.focused {
            (
                Some(palette.control.selected),
                border::STANDARD,
                Hsla::from(palette.accent.focus_ring),
            )
        } else if self.selected {
            (
                Some(palette.control.selected),
                hairline,
                Hsla::from(palette.control.selected_border),
            )
        } else {
            (None, hairline, transparent_black())
        };
        h_flex()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .rounded(radius::SM)
            .border(width)
            .border_color(edge)
            .map(|line| match fill {
                Some(fill) => line.bg(fill),
                None => line.hover(move |style| style.bg(hover)),
            })
    }

    /// Whether the row's quiet actions stay visible without a hover: under
    /// the keyboard cursor. The selected row keeps its time.
    fn shows_actions(self) -> bool {
        self.focused
    }
}

impl WorkspaceView {
    pub(super) fn folder_row(
        &self,
        folder: &FolderRow,
        focused: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let palette = Palette::of(cx);
        let hairline = border::hairline(window.scale_factor());
        let key = folder.key.clone();
        let new_folder = folder.key.clone();
        let path = folder.key.as_deref().unwrap_or("");
        let description = folder.totals.description();
        let missing = self.missing_folder(folder.key.as_deref());
        let label = folder_label(folder, &description, missing);
        let tooltip: SharedString = folder
            .key
            .as_ref()
            .map_or_else(
                || label.clone(),
                |path| {
                    let warning = if missing {
                        "\nWorking folder missing"
                    } else {
                        ""
                    };
                    format!("{path}\n{description}{warning}")
                },
            )
            .into();
        let emphasis = Emphasis {
            selected: false,
            focused,
        };
        let toggle = h_flex()
            .id(SharedString::from(format!("folder-{path}")))
            .test_support()
            .role(Role::Button)
            .aria_label(label.clone())
            .aria_expanded(!folder.collapsed)
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .gap(space::SM)
            .px(space::SM)
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .child(folder_icon(
                if folder.collapsed {
                    "icons/chevron-right.svg"
                } else {
                    "icons/chevron-down.svg"
                },
                palette,
            ))
            .child(folder_name(folder, palette))
            .when(missing, |line| {
                line.child(marks::missing_folder(
                    format!("folder-missing-{path}").into(),
                    cx,
                ))
            })
            .when(folder.collapsed, |line| {
                line.child(marks::status_mark(
                    folder.totals.urgent,
                    format!("folder-status-{path}").into(),
                    cx,
                ))
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_folder(key.clone(), window, cx);
            }));
        let add = (self.shell.page != Page::Archived).then(|| {
            quiet_action(emphasis).child(
                IconButton::new(
                    "new-in-folder",
                    "icons/plus.svg",
                    "New thread in this folder",
                )
                .compact()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_in_folder(new_folder.clone(), window, cx);
                })),
            )
        });
        h_flex()
            .id(SharedString::from(format!("sidebar-group-{path}")))
            .test_support()
            .group(ROW_GROUP)
            .role(Role::TreeItem)
            .aria_label(label)
            .aria_expanded(!folder.collapsed)
            .when(focused, StatefulInteractiveElement::aria_active_descendant)
            .h(control::LIST_ROW)
            .w_full()
            .child(
                emphasis
                    .surface(palette, hairline)
                    .child(toggle)
                    .children(add),
            )
    }

    pub(super) fn thread_row(
        &self,
        row: &ThreadRow,
        focused: bool,
        now: u64,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        #[cfg(feature = "snapshots")]
        crate::snapshots::measure::work::sidebar_row();
        let palette = Palette::of(cx);
        let hairline = border::hairline(window.scale_factor());
        let id = &row.summary.info.id;
        let target = id.clone();
        let emphasis = Emphasis {
            selected: self.active.as_ref() == Some(id)
                && self.new_thread.draft.is_none()
                && self.shell.page != Page::Attention,
            focused,
        };
        let status = Status::of(&row.summary);
        let folder_missing = self.missing_folder(row.summary.working_directory.as_deref());
        let waiting = self
            .shell
            .waiting_modes
            .get(id)
            .copied()
            .map(crate::permission_mode::label);
        let time = recency(
            row.summary
                .turn_started_at_ms
                .unwrap_or(row.summary.updated_at_ms),
            now,
        );
        let accessible = thread_label(row, status, waiting, folder_missing);
        let line = if self.renaming(id) {
            self.rename_input(cx).into_any_element()
        } else {
            let tooltip: SharedString =
                thread_tooltip(row, status, &time, waiting, folder_missing).into();
            h_flex()
                .id(SharedString::from(format!("sidebar-{id}")))
                .test_support()
                .role(Role::Button)
                .aria_label(accessible.clone())
                .flex_1()
                .min_w_0()
                .h_full()
                .items_center()
                .gap(space::SM)
                .px(space::SM)
                .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                .child(marks::status_mark(
                    if row.child_needs_attention {
                        Status::Waiting
                    } else {
                        status
                    },
                    format!("status-{id}").into(),
                    cx,
                ))
                .child(thread_title(row, emphasis, palette))
                .when(row.summary.pinned, |line| {
                    line.child(marks::pin(format!("pin-{id}").into(), cx))
                })
                .when(folder_missing, |line| {
                    line.child(marks::missing_folder(format!("missing-{id}").into(), cx))
                })
                .child(time_slot(&time, emphasis, palette))
                .on_click(
                    cx.listener(move |this, _, window, cx| this.select_thread(&target, window, cx)),
                )
                .into_any_element()
        };
        h_flex()
            .id(SharedString::from(format!("sidebar-item-{id}")))
            .test_support()
            .group(ROW_GROUP)
            .role(Role::TreeItem)
            .aria_label(accessible)
            .aria_selected(emphasis.selected)
            .when_some(row.children_expanded, |line, expanded| {
                line.aria_expanded(expanded)
            })
            .when(focused, StatefulInteractiveElement::aria_active_descendant)
            .h(control::LIST_ROW)
            .w_full()
            .pl(control::TREE_INDENT * row.indent() as f32)
            .child(
                emphasis
                    .surface(palette, hairline)
                    .children(
                        row.children_expanded
                            .map(|expanded| child_toggle(id, expanded, cx)),
                    )
                    .child(line)
                    .child(quiet_action(emphasis).child(self.row_menu(id, cx))),
            )
    }
}

fn child_toggle(
    id: &avcode_events::ThreadId,
    expanded: bool,
    cx: &Context<WorkspaceView>,
) -> IconButton {
    let target = id.clone();
    IconButton::new(
        SharedString::from(format!("children-{id}")),
        if expanded {
            "icons/chevron-down.svg"
        } else {
            "icons/chevron-right.svg"
        },
        if expanded {
            "Collapse child threads"
        } else {
            "Expand child threads"
        },
    )
    .compact()
    .expanded(expanded)
    .on_click(cx.listener(move |this, _, _, cx| this.toggle_children(&target, cx)))
}

/// A row action that appears over the end of the row on hover, and stays
/// while the row is under the keyboard cursor.
fn quiet_action(emphasis: Emphasis) -> Div {
    div()
        .absolute()
        .top_0()
        .right(space::XXS)
        .h_full()
        .flex()
        .items_center()
        .occlude()
        .when(!emphasis.shows_actions(), |action| {
            action
                .invisible()
                .group_hover(ROW_GROUP, |style| style.visible())
        })
}

fn thread_title(row: &ThreadRow, emphasis: Emphasis, palette: &Palette) -> Div {
    let unread = row.summary.unread;
    div()
        .flex_1()
        .min_w_0()
        .truncate()
        .text_size(typography::LABEL.size)
        .line_height(typography::LABEL.line_height)
        .font_weight(if unread {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::NORMAL
        })
        .text_color(if unread || emphasis.selected {
            palette.text.primary
        } else {
            palette.text.secondary
        })
        .child(row.labels().display_title.clone())
}

/// The time at the end of the row, in its short form ("14m"; the tooltip
/// says "14m ago"). It keeps at least a hit area's width so the row menu
/// that replaces it on hover never covers the title.
fn time_slot(time: &str, emphasis: Emphasis, palette: &Palette) -> Div {
    let time = SharedString::from(time.trim_end_matches(" ago").to_owned());
    h_flex()
        .flex_none()
        .min_w(control::MIN_HIT_AREA)
        .justify_end()
        .child(
            div()
                .text_size(typography::SMALL.size)
                .line_height(typography::SMALL.line_height)
                .text_color(palette.text.muted)
                .whitespace_nowrap()
                .map(|time| {
                    if emphasis.shows_actions() {
                        time.invisible()
                    } else {
                        time.group_hover(ROW_GROUP, |style| style.invisible())
                    }
                })
                // A label, so off-screen checks can read the time.
                .child(Label::new(time).text_color(palette.text.muted)),
        )
}

fn folder_icon(path: &'static str, palette: &Palette) -> Svg {
    svg()
        .path(path)
        .size(icon::XS)
        .flex_none()
        .text_color(palette.text.muted)
}

/// The folder's name and, when two folders share a name, the parent path
/// that tells them apart, on one line.
fn folder_name(folder: &FolderRow, palette: &Palette) -> Div {
    h_flex()
        .flex_1()
        .min_w_0()
        .items_baseline()
        .gap(space::XS)
        .text_size(typography::SMALL.size)
        .line_height(typography::SMALL.line_height)
        .child(folder_icon("icons/folder.svg", palette).mr(space::XXS))
        .child(
            div()
                .flex_shrink_0()
                .max_w_full()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.text.secondary)
                .child(folder.name.clone()),
        )
        .children(folder.context.clone().map(|context| {
            div()
                .min_w_0()
                .truncate()
                .text_color(palette.text.muted)
                .child(context)
        }))
}
