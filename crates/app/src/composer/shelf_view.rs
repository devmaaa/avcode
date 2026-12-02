//! A shelf of the Constructor Dock as drawn: the Decision Deck's front
//! sheet running under the composer's top edge, its title or tabs, an
//! etched seam, the rows, and a footer where the module has one.

use gpui_kit::component::v_flex;
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::dock::shelf::{Pick, Row, Shelf};
use crate::surface::press::{self, Press, looks};
use crate::surface::{
    Edge, EdgeOf as _, Entrance, EtchedSeparator, IconButton, KeyCap, enter, scroll_area,
};
use crate::theme::motion;
use crate::theme::scale::{control, icon, shelf, space, typography};
use crate::theme::tokens::{Palette, StateKind};
use crate::view::WorkspaceView;

mod harness;
mod model_row;
mod reasoning;

pub(crate) use harness::{HarnessShelf, Notice, ShelfFooter, TabState};

/// What a shelf shows.
pub(crate) struct ShelfView<'a> {
    pub(crate) shelf: Shelf,
    pub(crate) rows: &'a [Row],
    pub(crate) highlighted: Option<usize>,
    /// The list's scroll, so the keyboard keeps the highlighted row in view.
    pub(crate) scroll: &'a ScrollHandle,
    pub(crate) agents: Option<(usize, UniformListScrollHandle)>,
    pub(crate) focus: &'a FocusHandle,
    pub(crate) harness: Option<HarnessShelf>,
}

pub(crate) fn render(
    mut view: ShelfView<'_>,
    window: &Window,
    cx: &Context<WorkspaceView>,
) -> AnyElement {
    let _ = window;
    let palette = Palette::of(cx);
    let (id, label) = match view.shelf {
        Shelf::Mode => ("mode-shelf", "Permission mode"),
        Shelf::Folder => ("folder-shelf", "Working folder"),
        Shelf::Harness => ("harness-shelf", "Harness and model"),
        Shelf::Agents => ("agents-shelf", "Agents in this thread"),
    };
    // The sheet itself has no fill: its bar paints the top and the paper
    // under it everything below, so the rounded edge is one surface's and
    // antialiases once (a filled sheet shows a second line around the bar).
    let sheet = crate::composer::deck_view::sheet(
        div()
            .id(id)
            .test_support()
            .role(Role::Dialog)
            .aria_label(label)
            .track_focus(view.focus),
        cx,
    )
    .pb(px(0.))
    .text_size(typography::CONTROL.size)
    .line_height(typography::CONTROL.line_height);
    let mut parts = match view.harness.take() {
        Some(harness) => harness::render(&view, &harness, cx),
        None => plain_shelf(&view, label, cx),
    };
    let rest = parts.split_off(1.min(parts.len()));
    let sheet = sheet.children(parts).child(
        v_flex()
            .w_full()
            .pb(crate::theme::scale::deck::TUCK)
            .bg(palette.surface.raised.background)
            .children(rest),
    );
    // It rises off the composer's edge each time it opens (`shelfIn`).
    enter(
        SharedString::from(format!("{id}-in")),
        Entrance::Shelf,
        sheet,
    )
    .into_any_element()
}

/// The permission mode and working folder shelves: the title bar, then the
/// rows and the folder shelf's footer action.
fn plain_shelf(
    view: &ShelfView<'_>,
    label: &'static str,
    cx: &Context<WorkspaceView>,
) -> Vec<AnyElement> {
    let (title, note) = match view.shelf {
        Shelf::Mode => ("Permission mode", "Applies to this thread"),
        Shelf::Agents => ("Agents in this thread", "Choose one to open it"),
        _ => ("Working folder", "Where this thread runs"),
    };
    if let Some((count, scroll)) = &view.agents {
        return vec![
            title_bar(title, note, cx).into_any_element(),
            EtchedSeparator.into_any_element(),
            agent_list(*count, scroll, cx).into_any_element(),
        ];
    }
    let (rows, footer): (Vec<_>, Vec<_>) = view
        .rows
        .iter()
        .enumerate()
        .partition(|(_, row)| row.pick != Pick::AddFolder);
    let list = scroll_area(
        v_flex()
            .id("shelf-rows")
            .test_support()
            .max_h(shelf::LIST_MAX)
            .py(shelf::LIST_Y)
            .px(shelf::LIST_X)
            .gap(shelf::TABS_GAP)
            .role(Role::ListBox)
            .aria_label(label)
            .children(
                rows.into_iter()
                    .map(|(index, row)| row_view(index, row, view.highlighted == Some(index), cx)),
            ),
        view.scroll,
        cx,
    );
    let mut parts = vec![
        title_bar(title, note, cx).into_any_element(),
        EtchedSeparator.into_any_element(),
        list.into_any_element(),
    ];
    parts.extend(footer.into_iter().map(|(index, row)| {
        v_flex()
            .child(EtchedSeparator)
            .child(foot_action(index, row, view.highlighted == Some(index), cx))
            .into_any_element()
    }));
    parts
}

fn agent_list(
    count: usize,
    scroll: &UniformListScrollHandle,
    cx: &Context<WorkspaceView>,
) -> impl IntoElement {
    let pitch = crate::theme::scale::deck::AGENT_PITCH;
    div()
        .id("shelf-rows")
        .test_support()
        .relative()
        .role(Role::ListBox)
        .aria_label("Agents in this thread")
        .px(shelf::LIST_X)
        .py(shelf::LIST_Y)
        .w_full()
        .child(
            uniform_list(
                "agent-shelf-rows",
                count,
                cx.processor(move |view, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|index| {
                            let (row, highlighted) = view.agent_shelf_row(index)?;
                            Some(div().h(pitch).child(row_view(index, &row, highlighted, cx)))
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(scroll)
            .h((pitch * count as f32).min(shelf::LIST_MAX))
            .w_full(),
        )
        // The list's scroll bar stays in view while it overflows.
        .child(
            div()
                .absolute()
                .inset_0()
                .child(crate::surface::vertical_scrollbar(scroll, cx)),
        )
}

fn title_bar(title: &'static str, note: &'static str, cx: &Context<WorkspaceView>) -> Div {
    let palette = Palette::of(cx);
    h_flex()
        .h(shelf::BAR)
        .edge_of(Edge::Top, crate::theme::scale::deck::RADIUS)
        .pl(shelf::BAR_PAD_LEFT)
        .pr(shelf::BAR_PAD_RIGHT)
        .gap(shelf::TITLE_GAP)
        .bg(palette.surface.sidebar.background)
        .child(
            div()
                .flex_none()
                .font_weight(FontWeight::BOLD)
                .text_color(palette.text.primary)
                .child(title),
        )
        .child(
            div()
                .flex_1()
                .truncate()
                .text_color(palette.text.muted)
                .child(format!("· {note}")),
        )
        .child(close_button(cx))
}

/// "Add another folder… ⌘O" in the folder shelf's footer (`.shelf-foot-action`).
fn foot_action(
    index: usize,
    row: &Row,
    highlighted: bool,
    cx: &Context<WorkspaceView>,
) -> impl IntoElement {
    let palette = Palette::of(cx);
    let line = h_flex()
        .id(row.id.clone())
        .test_support()
        .role(Role::ListBoxOption)
        .aria_label(match row.agent {
            Some(agent) => format!("{}, {}, {}", row.label, row.detail, agent.word()),
            None => format!("{}, {}", row.label, row.detail),
        })
        .w_full()
        .h(shelf::FOOT)
        .px(shelf::FOOT_PAD)
        .gap(shelf::FOOT_GAP)
        .text_size(typography::CAPTION.size)
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.text.secondary)
        .child(press::inked(
            svg()
                .path("icons/folder-plus.svg")
                .size(icon::GLYPH)
                .flex_none()
                .text_color(palette.text.secondary),
        ))
        .child(div().flex_1().child(row.label.clone()))
        .child(KeyCap::new(row.detail.clone()))
        .cursor_pointer()
        .on_click(cx.listener(move |view, _, window, cx| {
            view.pick_shelf_row(index, window, cx);
        }));
    // On the footer's paper; the hover fill replaces it at once.
    let look = if highlighted {
        looks::held(palette.control.selected, Vec::new(), palette.text.primary)
    } else {
        press::Look::new(
            press::Face::fill(palette.surface.paper_soft).ink(palette.text.secondary),
            press::Face::fill(palette.control.hover).ink(palette.text.primary),
            motion::ROW_SINK,
        )
    };
    Press::new(
        SharedString::from(format!("{}-face", row.id)),
        line,
        look,
        motion::INSTANT,
    )
    .inked()
}

pub(super) fn close_button(cx: &Context<WorkspaceView>) -> IconButton {
    IconButton::new("close-shelf", "icons/close.svg", "Close · Esc")
        .compact()
        .on_click(cx.listener(|view, _, window, cx| view.close_shelf(window, cx)))
}

/// One choice: its name, what it means, the check when it is in force, and
/// the highlight the keyboard moves.
fn row_view(index: usize, row: &Row, highlighted: bool, cx: &Context<WorkspaceView>) -> AnyElement {
    let palette = Palette::of(cx);
    let folder = matches!(row.pick, Pick::Folder(_));
    let mono = cx.theme().mono_font_family.clone();
    let mode = matches!(row.pick, Pick::Mode(..));
    let line = h_flex()
        .id(row.id.clone())
        .test_support()
        .role(Role::ListBoxOption)
        .aria_label(match row.agent {
            Some(agent) => format!("{}, {}, {}", row.label, row.detail, agent.word()),
            None => format!("{}, {}", row.label, row.detail),
        })
        .aria_selected(row.selected)
        .w_full()
        .py(shelf::ROW_Y)
        .px(shelf::ROW_X)
        .gap(space::SM)
        .rounded(shelf::ROW_RADIUS)
        .when(folder, |line| {
            line.child(
                svg()
                    .path("icons/folder.svg")
                    .size(icon::GLYPH)
                    .flex_none()
                    .text_color(palette.text.secondary),
            )
        })
        .when_some(row.agent, |line, agent| {
            line.child(agent_marks(&row.id, agent, cx))
        })
        .child(row_label(row, mode, palette))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .when(row.agent.is_some(), |detail| {
                    detail.flex_none().text_right()
                })
                .map(|detail| {
                    if folder {
                        detail
                            .font_family(mono.clone())
                            .text_size(typography::MICRO.size)
                    } else {
                        detail.text_size(typography::CAPTION.size)
                    }
                })
                .text_color(palette.text.muted)
                .child(row.detail.clone()),
        )
        .child(
            div()
                .flex_none()
                .size(icon::XS)
                .children(row.selected.then(|| {
                    svg()
                        .path("icons/check.svg")
                        .size(icon::XS)
                        .text_color(palette.text.primary)
                })),
        )
        .when(row.enabled, |line| {
            let pick = row.pick.clone();
            line.cursor_pointer()
                .on_click(cx.listener(move |view, _, window, cx| {
                    if let Pick::Thread(id) = &pick {
                        view.pick_agent(id, window, cx);
                    } else {
                        view.pick_shelf_row(index, window, cx);
                    }
                }))
        });
    let fill = if highlighted {
        Some(palette.control.selected)
    } else {
        row.selected.then_some(palette.control.active)
    };
    Press::new(
        SharedString::from(format!("{}-face", row.id)),
        line,
        looks::listed(palette, fill, Vec::new(), palette.text.secondary),
        motion::INSTANT,
    )
    .rounded(shelf::ROW_RADIUS)
    .disabled(!row.enabled)
    .into_any_element()
}

/// An Agents row's marks: the thread's state, in its own shape and tone
/// (its word is in the row's name), and its harness's mark in the brand
/// colour.
fn agent_marks(
    id: &SharedString,
    agent: super::dock::shelf::AgentMark,
    cx: &Context<WorkspaceView>,
) -> impl IntoElement {
    use crate::sidebar_status::Status;
    let palette = Palette::of(cx);
    let slot = div()
        .id(SharedString::from(format!("{id}-mark")))
        .aria_label(agent.word())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(icon::SM);
    // A delegated thread draws the one mark of its state, as the sidebar
    // does; the parent its own status.
    let state = match (agent.state, agent.status) {
        (Some(state), _) => slot.child(crate::conversation::delegation::mark::glyph(state, cx)),
        (None, Status::Waiting) => slot.child(crate::surface::attention_dot(cx)),
        (None, status) => slot.children(status.icon().map(|path| {
            svg()
                .path(path)
                .size(icon::XS)
                .text_color(palette.state.tone(status.state()).mark)
        })),
    };
    h_flex()
        .flex_none()
        .gap(space::XS)
        .child(state.test_support())
        .child(crate::surface::harness_mark(
            agent.harness,
            crate::theme::scale::deck::AGENT_MARK,
            palette,
        ))
}

/// A row's name: in the attention ink when it widens access, quieter when
/// it cannot be chosen, the italic muted `Untitled agent` for a blank
/// title; an agent's title takes the room the detail leaves.
fn row_label(row: &Row, mode: bool, palette: &Palette) -> Div {
    let untitled = row.agent.is_some_and(|agent| agent.untitled);
    let color = if untitled || !row.enabled {
        if untitled {
            palette.text.muted
        } else {
            palette.text.secondary
        }
    } else if row.caution {
        palette.state.tone(StateKind::Attention).foreground
    } else {
        palette.text.primary
    };
    div()
        .flex_none()
        .when(mode, |label| label.w(shelf::MODE_LABEL))
        .when(row.agent.is_none(), |label| {
            label.max_w(control::SHELF_LABEL)
        })
        .when(row.agent.is_some(), |label| label.flex_shrink(1.).min_w_0())
        .truncate()
        .font_weight(FontWeight(550.))
        .text_color(color)
        .when(untitled, |label| label.italic())
        .child(row.label.clone())
}
