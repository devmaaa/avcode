//! A working folder's header in the virtual sidebar: the folder mark that
//! turns into its chevron under the pointer or while folded, the name, the
//! thread count that gives way to "+" on hover. Every folder after the first
//! opens with an etched seam, so the folders read as separate blocks.

use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::labels::folder_label;
use super::rows::{Cursor, Emphasis, action_place};
use super::{Page, WorkspaceView, marks};
use crate::surface::press;
use crate::surface::{EtchedSeparator, IconButton, turned, tweened};
use crate::theme::motion;
use crate::theme::scale::{icon, sidebar, space, typography};
use crate::theme::tokens::Palette;
use crate::thread_index::{FolderRow, Pitch};

impl WorkspaceView {
    pub(super) fn folder_row(
        &self,
        folder: &FolderRow,
        cursor: Cursor,
        pitch: Pitch,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let palette = Palette::of(cx);
        let key = folder.key.clone();
        let new_folder = folder.key.clone();
        let path = folder.key.as_deref().unwrap_or("");
        let description = folder.totals.description();
        let missing = self.missing_folder(folder.key.as_deref());
        let label = folder_label(folder, &description, missing);
        let tooltip = folder_tooltip(folder, &label, &description, missing);
        let emphasis = Emphasis {
            selected: false,
            focused: cursor.ring,
            holding: false,
        };
        let open = self.holds_open_thread(folder);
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
            .gap(sidebar::FOLDER_GAP)
            .px(sidebar::FOLDER_PAD)
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .child(folder_mark(path, folder.collapsed, palette))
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
            .child(folder_count(folder.totals.threads, palette))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_folder(key.clone(), window, cx);
            }));
        let add = (self.shell.page != Page::Archived).then(|| self.add_in_folder(new_folder, cx));
        let ink = if open {
            palette.text.primary
        } else {
            palette.text.muted
        };
        let header = emphasis
            .surface(palette, sidebar::FOLDER, sidebar::FOLDER_RADIUS)
            .flex_none()
            .w_full()
            .child(toggle)
            .children(add);
        let header = emphasis
            .press(
                format!("folder-face-{path}").into(),
                header,
                (sidebar::FOLDER_RADIUS, motion::ROW, ink),
                palette,
            )
            .held(false);
        div()
            .id(SharedString::from(format!("sidebar-group-{path}")))
            .test_support()
            .role(Role::TreeItem)
            .aria_label(label)
            .aria_expanded(!folder.collapsed)
            .when(
                cursor.here,
                StatefulInteractiveElement::aria_active_descendant,
            )
            .relative()
            .h(pitch.height())
            .w_full()
            .flex()
            .flex_col()
            .pt(pitch.above)
            .px(sidebar::BLOCK_PAD)
            .when_some(pitch.seam, |row, seam| {
                row.child(
                    div()
                        .absolute()
                        .top(seam)
                        .left_0()
                        .w_full()
                        .child(EtchedSeparator),
                )
            })
            .child(header)
    }

    /// "+": the pointer's shortcut to a new thread in the folder, shown
    /// under the pointer only; the keyboard cursor keeps the count (⌘N
    /// starts a thread anyway).
    fn add_in_folder(&self, folder: Option<String>, cx: &Context<Self>) -> press::Follow<Div> {
        pointer_only(
            action_place().child(
                IconButton::new(
                    "new-in-folder",
                    "icons/plus.svg",
                    "New thread in this folder",
                )
                .compact()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_in_folder(folder.clone(), window, cx);
                })),
            ),
            true,
        )
    }

    /// Whether the open thread works in `folder`, which brightens its name.
    fn holds_open_thread(&self, folder: &FolderRow) -> bool {
        self.new_thread.draft.is_none()
            && self
                .active
                .as_ref()
                .and_then(|id| self.summary(id))
                .is_some_and(|open| open.working_directory == folder.key)
    }
}

/// The folder mark: the folder at rest, its chevron under the pointer (the
/// two cross-fade over [`motion::SWAP`]), and the chevron turned to point
/// right while the folder is folded (over [`motion::FOLD`]).
fn folder_mark(path: &str, collapsed: bool, palette: &Palette) -> Div {
    let chevron = turned(
        SharedString::from(format!("folder-chevron-{path}")),
        svg()
            .path("icons/chevron-down.svg")
            .size(icon::GLYPH)
            .text_color(palette.text.muted),
        (collapsed, -0.25),
        motion::FOLD,
    );
    let folder = svg()
        .path("icons/folder.svg")
        .size(icon::GLYPH)
        .text_color(palette.text.muted);
    let swap = SharedString::from(format!("folder-swap-{path}"));
    let layer = || {
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
    };
    let icons = press::follow(
        div().relative().size_full().child(layer().child(folder)),
        move |icons, lit| {
            let shown = if collapsed || lit.hovered { 1. } else { 0. };
            tweened(
                swap,
                icons,
                (shown, motion::SWAP),
                move |icons, chevron_shown| {
                    icons
                        .opacity(1. - chevron_shown)
                        .when(chevron_shown >= 1., |icons| icons.invisible())
                },
            )
        },
    );
    let swap_in = SharedString::from(format!("folder-swap-in-{path}"));
    let chevron = press::follow(layer().child(chevron), move |layer, lit| {
        let shown = if collapsed || lit.hovered { 1. } else { 0. };
        tweened(swap_in, layer, (shown, motion::SWAP), press::faded)
    });
    div()
        .relative()
        .flex_none()
        .size(icon::SM)
        .child(icons)
        .child(chevron)
}

/// Shown while the pointer is over the header, switched as the prototype
/// does (`display: none`), or hidden while it is when `under` is false.
fn pointer_only<E: Styled + IntoElement + 'static>(element: E, under: bool) -> press::Follow<E> {
    press::follow(element, move |element, lit| {
        if lit.hovered == under {
            element
        } else {
            element.invisible()
        }
    })
}

/// The folder's name and, when two folders share a name, the parent path
/// that tells them apart, on one line.
fn folder_name(folder: &FolderRow, palette: &Palette) -> Div {
    h_flex()
        .flex_1()
        .min_w_0()
        .items_baseline()
        .gap(space::XS)
        .text_size(typography::CAPTION.size)
        .line_height(typography::CAPTION.line_height)
        // Cut in the middle: folders often differ only at the end.
        .child(press::inked(
            div()
                .id(SharedString::from(format!(
                    "folder-name-{}",
                    folder.key.as_deref().unwrap_or("")
                )))
                .flex_shrink_0()
                .max_w_full()
                .truncate()
                .text_ellipsis_middle()
                .font_weight(FontWeight::SEMIBOLD)
                .child(folder.name.clone())
                .test_support(),
        ))
        .children(folder.context.clone().map(|context| {
            div()
                .min_w_0()
                .truncate()
                .text_ellipsis_middle()
                .text_color(palette.text.muted)
                .child(context)
        }))
}

fn folder_count(count: usize, palette: &Palette) -> press::Follow<Div> {
    pointer_only(
        div()
            .flex_none()
            .text_size(typography::STAMP.size)
            .line_height(typography::STAMP.line_height)
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.text.muted)
            .child(crate::thread_index::count(count)),
        false,
    )
}

/// The folder's path and what it holds, and a warning when it is gone.
fn folder_tooltip(
    folder: &FolderRow,
    label: &str,
    description: &str,
    missing: bool,
) -> SharedString {
    folder
        .key
        .as_ref()
        .map_or_else(
            || label.to_owned(),
            |path| {
                let warning = if missing {
                    "\nWorking folder missing"
                } else {
                    ""
                };
                format!("{path}\n{description}{warning}")
            },
        )
        .into()
}
