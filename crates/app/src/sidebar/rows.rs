//! Thread rows of the virtual sidebar: one dense line each, in a row whose
//! height comes from its kind ([`crate::thread_index::Pitch`]), so the list
//! stays virtual.
//!
//! A thread row is the status mark slot, the title on one line, the pin and
//! missing-folder marks, and the time. The harness, the mode and the folder
//! state are in the tooltip and the accessible label. The row menu takes the
//! time's place while the row is hovered or under the keyboard cursor. A
//! parent with child threads shows its status mark at rest and its toggle
//! under the pointer or while its children are folded.

use gpui_kit::component::h_flex;
use gpui_kit::component::label::Label;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::connector::{Connector, connector, stem_under_mark};
use super::labels::{thread_label, thread_tooltip};
use super::parent_click::Viewing;
use super::{Page, WorkspaceView, marks};
use crate::preferences::Grouping;
use crate::sidebar_status::Status;
use std::time::Duration;

use crate::surface::harness_mark::{harness_mark, harness_of};
use crate::surface::press::{self, By, Press, looks};
use crate::surface::turned;
use crate::theme::motion;
use crate::theme::scale::TextStyle;
use crate::theme::scale::{border, icon, sidebar, space, typography};
use crate::theme::tokens::Palette;
use crate::thread::delegation::CardState;
use crate::thread_index::{Pitch, ThreadRow, agent, recency};

/// The list's keyboard cursor on one row. The ring is drawn only while the
/// person is moving by keyboard: a pointer click opens a row without leaving
/// a ring on it, so a click never reads as a second kind of selection.
#[derive(Clone, Copy)]
pub(super) struct Cursor {
    /// The cursor is on this row (what assistive technology is told).
    pub(super) here: bool,
    /// The ring is drawn.
    pub(super) ring: bool,
}

impl Cursor {
    pub(super) fn on(here: bool, by_keyboard: bool) -> Self {
        Self {
            here,
            ring: here && by_keyboard,
        }
    }
}

/// How a row shows the selection and the keyboard cursor.
#[derive(Clone, Copy)]
pub(super) struct Emphasis {
    pub(super) selected: bool,
    pub(super) focused: bool,
    /// A parent whose descendant is open: the well at 45 %.
    pub(super) holding: bool,
}

impl Emphasis {
    /// The rounded line inside a row, with the focus ring under the
    /// keyboard cursor (a ring alone, so a cursor beside the latch never
    /// reads as a second selection). Its fill is painted by [`Self::press`].
    pub(super) fn surface(self, palette: &Palette, height: Pixels, radius: Pixels) -> Div {
        h_flex()
            .relative()
            .flex_1()
            .min_w_0()
            .h(height)
            .items_center()
            .rounded(radius)
            .when(self.focused, |line| {
                line.border(border::STANDARD)
                    .border_color(palette.accent.focus_ring)
            })
    }

    /// The row's face: the Recessed Latch (milled well) when selected, the
    /// quiet hover fill fading in over `fade` otherwise, its words going
    /// from `ink` to the primary ink. Either sinks a little under a press.
    /// Its quiet actions show under the pointer and the keyboard cursor.
    pub(super) fn press(
        self,
        id: SharedString,
        line: Div,
        (radius, fade, ink): (Pixels, Duration, Rgba),
        palette: &Palette,
    ) -> Press<Div> {
        let look = if self.selected {
            looks::latched(palette)
        } else if self.holding {
            looks::holding(palette)
        } else {
            looks::row(palette, ink)
        };
        Press::new(id, line, look, fade)
            .rounded(radius)
            .held(self.shows_actions())
    }

    /// Whether the row's quiet actions stay visible without a hover: under
    /// the keyboard cursor. The selected row keeps its time.
    pub(super) fn shows_actions(self) -> bool {
        self.focused
    }
}

/// The two row shapes: a root thread and a child thread.
#[derive(Clone, Copy)]
struct Shape {
    fade: Duration,
    height: Pixels,
    radius: Pixels,
    padding: (Pixels, Pixels),
    gap: Pixels,
    text: TextStyle,
    weight: FontWeight,
}

impl Shape {
    fn of(depth: usize) -> Self {
        if depth == 0 {
            Self {
                fade: motion::ROW,
                height: sidebar::THREAD,
                radius: sidebar::THREAD_RADIUS,
                padding: (sidebar::THREAD_PAD, sidebar::THREAD_PAD),
                gap: sidebar::THREAD_GAP,
                text: typography::ROW,
                weight: typography::ROW.weight,
            }
        } else {
            Self {
                fade: motion::CHILD_ROW,
                height: sidebar::CHILD,
                radius: sidebar::CHILD_RADIUS,
                padding: (sidebar::CHILD_PAD_LEFT, sidebar::THREAD_PAD),
                gap: sidebar::CHILD_GAP,
                text: typography::CONTROL,
                weight: FontWeight::NORMAL,
            }
        }
    }
}

impl WorkspaceView {
    pub(super) fn thread_row(
        &self,
        row: &ThreadRow,
        (cursor, last): (Cursor, bool),
        pitch: Pitch,
        now: u64,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        #[cfg(feature = "snapshots")]
        crate::snapshots::measure::work::sidebar_row();
        let palette = Palette::of(cx);
        let id = &row.summary.info.id;
        let selected = self.active.as_ref() == Some(id)
            && self.new_thread.draft.is_none()
            && self.shell.page != Page::Attention;
        let viewing = row
            .children_expanded
            .map(|expanded| (self.viewing(id, selected), expanded));
        let emphasis = Emphasis {
            selected,
            focused: cursor.ring,
            holding: viewing.is_some_and(|(viewing, _)| viewing == Viewing::Descendant),
        };
        let shape = Shape::of(row.indent());
        let status = Status::of(&row.summary);
        let agent = (row.summary.delegated_harness.is_some() && row.summary.info.parent.is_some())
            .then(|| self.agent_state(&row.summary));
        let word = agent.map_or_else(|| status.label(), CardState::label);
        let folder_missing = self.missing_folder(row.summary.working_directory.as_deref());
        let waiting = self
            .shell
            .waiting_modes
            .get(id)
            .copied()
            .map(crate::permission_mode::label);
        let time = self.row_time(row, agent, now);
        let accessible = thread_label(row, word, waiting, folder_missing);
        let line = if self.renaming(id) {
            self.rename_input(cx).into_any_element()
        } else {
            let tooltip: SharedString =
                thread_tooltip(row, word, &time, waiting, folder_missing).into();
            let target = id.clone();
            h_flex()
                .id(SharedString::from(format!("sidebar-{id}")))
                .test_support()
                .role(Role::Button)
                .aria_label(accessible.clone())
                .flex_1()
                .min_w_0()
                .h_full()
                .items_center()
                .gap(shape.gap)
                .pl(shape.padding.0)
                .pr(shape.padding.1)
                .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                .child(mark_slot(row, (shown(row, status), agent), cx))
                .when(row.indent() > 0, |line| {
                    line.child(harness_mark(harness_of(&row.summary), icon::XS, palette))
                })
                .child(thread_title(row, emphasis, shape, palette))
                // A delegated thread's slot shows its state: unread is its
                // own dot after the title.
                .when(agent.is_some() && row.summary.unread, |line| {
                    line.child(marks::unread(cx))
                })
                .when(row.summary.pinned, |line| {
                    line.child(marks::pin(format!("pin-{id}").into(), cx))
                })
                .when(folder_missing, |line| {
                    line.child(marks::missing_folder(format!("missing-{id}").into(), cx))
                })
                .child(row_end(row, &time, palette))
                .on_click(cx.listener(move |this, _, window, cx| match viewing {
                    Some(viewing) => this.click_parent(&target, viewing, window, cx),
                    None => this.select_thread(&target, window, cx),
                }))
                .into_any_element()
        };
        let grouped = self.shell.preferences.value.grouping == Grouping::Folder;
        let content = self.row_face(row, (emphasis, shape), line, pitch, cx);
        let outer = h_flex()
            .id(SharedString::from(format!("sidebar-item-{id}")))
            .test_support()
            .role(Role::TreeItem)
            .aria_label(accessible)
            .aria_selected(emphasis.selected)
            .when_some(row.children_expanded, |line, expanded| {
                line.aria_expanded(expanded)
            })
            .when(
                cursor.here,
                StatefulInteractiveElement::aria_active_descendant,
            )
            .h(pitch.height())
            .w_full()
            .items_start()
            .pr(sidebar::BLOCK_PAD);
        nest(
            outer,
            (grouped, row.indent()),
            emphasis.selected || self.holds_active(row),
            (last, pitch),
            palette,
        )
        .child(content)
    }

    /// The row's line on its face: the title line, the children's toggle
    /// and the row menu that fades in at its end.
    fn row_face(
        &self,
        row: &ThreadRow,
        (emphasis, shape): (Emphasis, Shape),
        line: AnyElement,
        pitch: Pitch,
        cx: &Context<Self>,
    ) -> Press<Div> {
        let palette = Palette::of(cx);
        let id = &row.summary.info.id;
        let content = emphasis
            .surface(palette, shape.height, shape.radius)
            .mt(pitch.above)
            .child(line)
            .child(quiet_action().child(self.row_menu(id, cx)));
        emphasis.press(
            format!("row-{id}").into(),
            content,
            (shape.radius, shape.fade, title_ink(row, palette)),
            palette,
        )
    }

    /// Whether the open thread is in the same working folder as `row`, so
    /// the folder's guide brightens.
    fn holds_active(&self, row: &ThreadRow) -> bool {
        self.active
            .as_ref()
            .and_then(|id| self.summary(id))
            .is_some_and(|open| open.working_directory == row.summary.working_directory)
    }
}

/// The indent of a thread row: the folder guide when grouped, and the
/// curved connector in front of a child thread.
fn nest<E: Styled + ParentElement + IntoElement>(
    row: E,
    (grouped, indent): (bool, usize),
    active: bool,
    (last, pitch): (bool, Pitch),
    palette: &Palette,
) -> E {
    let guide = if active {
        palette.surface.folder_guide_active
    } else {
        palette.surface.folder_guide
    };
    let children = sidebar::CHILD_INDENT * indent as f32;
    let row = if grouped {
        row.pl(sidebar::GUIDE_X)
            .child(
                div()
                    .h(pitch.guide)
                    .w(border::STANDARD)
                    .flex_none()
                    .bg(guide),
            )
            .child(div().w(sidebar::GUIDE_GAP + children).flex_none())
    } else {
        row.pl(sidebar::BLOCK_PAD + children)
    };
    row.when(indent > 0, |line| {
        let start = if grouped {
            sidebar::GUIDE_X + border::STANDARD + sidebar::GUIDE_GAP
        } else {
            sidebar::BLOCK_PAD
        };
        let parent_pad = if indent == 1 {
            sidebar::THREAD_PAD
        } else {
            sidebar::CHILD_PAD_LEFT
        };
        line.relative().child(connector(Connector {
            stem: stem_under_mark(
                start + sidebar::CHILD_INDENT * (indent - 1) as f32,
                parent_pad,
            ),
            // The row's own line and nothing more: siblings meet end to end.
            top: pitch.above,
            line: pitch.line,
            last,
            color: palette.text.primary,
            dark: palette.dark,
        }))
    })
}

/// The mark a row shows: a folded parent says a child waits.
fn shown(row: &ThreadRow, status: Status) -> Status {
    if row.child_needs_attention {
        Status::Waiting
    } else {
        status
    }
}

/// A parent's count and chevron, or any other row's time.
fn row_end(row: &ThreadRow, time: &str, palette: &Palette) -> AnyElement {
    match row.children_expanded {
        Some(expanded) => parent_chevron(row, expanded, palette).into_any_element(),
        None => time_slot(&row.summary.info.id, time, palette).into_any_element(),
    }
}

impl WorkspaceView {
    /// A row's time: a delegated thread's elapsed time, as the Recessed
    /// Well shows it, asking for the next second while it moves; any other
    /// thread's age, asking to wake when its words change.
    fn row_time(&self, row: &ThreadRow, agent: Option<CardState>, now: u64) -> String {
        let summary = &row.summary;
        if agent.is_some() {
            if agent::ticking(summary) {
                self.shows_seconds();
            }
            return crate::conversation::turn::elapsed_label(agent::elapsed(summary, now));
        }
        let then = summary.turn_started_at_ms.unwrap_or(summary.updated_at_ms);
        if row.children_expanded.is_none()
            && let Some(at) = crate::thread_index::recency_changes_at(then, now)
        {
            self.label_changes_at(at);
        }
        recency(then, now)
    }
}

/// The mark in a row's slot: a delegated thread's state as every surface
/// shows it, else the thread's status. A folded parent's attention wins.
fn mark_slot(row: &ThreadRow, (status, agent): (Status, Option<CardState>), cx: &App) -> Div {
    let id = &row.summary.info.id;
    let id: SharedString = format!("status-{id}").into();
    div()
        .flex_none()
        .size(icon::SM)
        .flex()
        .items_center()
        .justify_center()
        .child(match agent.filter(|_| !row.child_needs_attention) {
            Some(state) => crate::conversation::delegation::mark::mark(state, id, cx),
            None => marks::status_mark(status, id, cx),
        })
}

/// The end of a parent row: how many children it has and the chevron that
/// turns while they are folded. The whole row is the toggle
/// ([`super::parent_click`]); this only shows the state, and the row's
/// expanded state is announced with it.
fn parent_chevron(row: &ThreadRow, expanded: bool, palette: &Palette) -> press::Follow<Div> {
    let id = &row.summary.info.id;
    let count = row.children;
    let chevron = svg()
        .path("icons/chevron-down.svg")
        .size(icon::XS)
        .flex_none()
        .text_color(palette.text.muted);
    press::conceal(
        h_flex()
            .flex_none()
            .gap(space::XXS)
            .text_size(typography::STAMP.size)
            .line_height(typography::STAMP.line_height)
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.text.muted)
            .child(Label::new(crate::thread_index::count(count)).text_color(palette.text.muted))
            .child(turned(
                SharedString::from(format!("children-chevron-{id}")),
                chevron,
                (!expanded, -0.25),
                motion::TURN,
            )),
        By::Shown,
    )
}

/// The place of a row action over the end of the row; [`quiet_action`]
/// fades it in on hover and keeps it while the row is under the keyboard
/// cursor.
pub(super) fn action_place() -> Div {
    div()
        .absolute()
        .top_0()
        .right(space::XXS)
        .h_full()
        .flex()
        .items_center()
        .occlude()
}

/// A row action that fades in with its row's hover or keyboard cursor.
pub(super) fn quiet_action() -> QuietAction {
    QuietAction(Vec::new())
}

/// A row action's children, revealed with the row.
pub(super) struct QuietAction(Vec<AnyElement>);

impl QuietAction {
    pub(super) fn child(mut self, child: impl IntoElement) -> Self {
        self.0.push(child.into_any_element());
        self
    }
}

impl IntoElement for QuietAction {
    type Element = press::Follow<Div>;

    fn into_element(self) -> Self::Element {
        press::reveal(action_place().children(self.0), By::Shown)
    }
}

/// The colour of a row's title at rest: secondary for a root thread, muted
/// for a child.
fn title_ink(row: &ThreadRow, palette: &Palette) -> Rgba {
    if row.indent() == 0 {
        palette.text.secondary
    } else {
        palette.text.muted
    }
}

fn thread_title(
    row: &ThreadRow,
    emphasis: Emphasis,
    shape: Shape,
    palette: &Palette,
) -> press::Follow<Div> {
    // Unread shows as its dot; only the open thread's title is strong. The
    // others take the hover's ink as it fades in.
    let strong = emphasis.selected || emphasis.holding;
    let rest = title_ink(row, palette);
    press::inked(
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_size(shape.text.size)
            .line_height(shape.text.line_height)
            .font_weight(if strong {
                FontWeight::SEMIBOLD
            } else {
                shape.weight
            })
            .text_color(if strong { palette.text.primary } else { rest })
            .when(row.labels().untitled, |title| title.italic())
            .child(row.labels().display_title.clone()),
    )
}

/// The time at the end of the row, in its short form ("14m"; the tooltip
/// says "14m ago"). The row menu takes its place on hover.
fn time_slot(id: &avcode_events::ThreadId, time: &str, palette: &Palette) -> Div {
    let time = SharedString::from(time.trim_end_matches(" ago").to_owned());
    let stamp = div()
        .id(SharedString::from(format!("sidebar-time-{id}")))
        .test_support()
        .aria_label(time.clone())
        .text_size(typography::STAMP.size)
        .line_height(typography::STAMP.line_height)
        .text_color(palette.text.muted)
        .whitespace_nowrap()
        // A label, so off-screen checks can read the time.
        .child(Label::new(time).text_color(palette.text.muted));
    h_flex()
        .flex_none()
        .justify_end()
        .child(press::conceal(stamp, By::Shown))
}

#[cfg(test)]
mod tests {
    use super::Cursor;

    #[test]
    fn the_ring_is_drawn_only_for_keyboard_movement() {
        // (the cursor is on the row, the last input was the keyboard, ring)
        let cases = [
            (true, true, true),
            (true, false, false),
            (false, true, false),
            (false, false, false),
        ];
        for (here, by_keyboard, ring) in cases {
            let cursor = Cursor::on(here, by_keyboard);
            assert_eq!(cursor.here, here);
            assert_eq!(cursor.ring, ring);
        }
    }
}
