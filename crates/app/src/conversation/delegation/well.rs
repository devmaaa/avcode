//! The Recessed Well: the cohort of delegated threads a turn started,
//! inside the parent thread as one machined inset. Its header is the meter
//! and the count; its body lists one row per delegated thread, each of
//! which opens that thread. What it shows is decided as data ([`model`],
//! [`layout`], [`path`]); [`view`] and [`row`] only draw it.

mod actions;
mod layout;
mod model;
mod path;
mod row;
mod view;
pub(crate) mod work;

use avcode_events::{DelegationId, ThreadId};
use gpui_kit::{AnyElement, App, FocusHandle, Pixels, ScrollHandle, WeakEntity, Window};

use crate::theme::scale::column;
use crate::thread::questions::DecisionId;
use crate::view::WorkspaceView;

pub(crate) use layout::{CONFIRM, Grid, Rows, Slice};
pub(crate) use model::{File, PILLS, Tally, Title, WellRow, overlaps};

/// One well, ready to draw. Every row is counted; only the rows in the
/// body's window are built.
pub(crate) struct Well {
    /// The conversation item of the cohort's first delegation; the well's
    /// element ids and its fold use it.
    pub(crate) key: usize,
    /// What the header counts.
    pub(crate) tally: Tally,
    /// The paths two unfinished rows edit.
    pub(crate) overlaps: Vec<String>,
    /// The rows' heights, as arithmetic.
    pub(crate) rows: Rows,
    /// The rows in the body's window, with what each can do.
    pub(crate) drawn: Vec<(WellRow, Controls)>,
    pub(crate) slice: Slice,
    pub(crate) scroll: ScrollHandle,
    pub(crate) folded: bool,
    pub(crate) grid: Grid,
    pub(crate) owner: Owner,
}

/// The body's scroll position, kept with the well's key.
pub(crate) fn scroll(key: usize, window: &mut Window, cx: &mut App) -> ScrollHandle {
    window
        .use_keyed_state(("recessed-well-scroll", key), cx, |_, _| {
            ScrollHandle::new()
        })
        .read(cx)
        .clone()
}

/// The rows in the body's window at its scroll position.
pub(crate) fn slice(rows: &Rows, scroll: &ScrollHandle) -> Slice {
    rows.slice(-scroll.offset().y)
}

/// The parent thread the well belongs to, for its controls.
#[derive(Clone)]
pub(crate) struct Owner {
    pub(crate) view: WeakEntity<WorkspaceView>,
    pub(crate) tab: ThreadId,
}

/// What a row can do.
pub(crate) struct Controls {
    pub(crate) open: Option<Open>,
    pub(crate) cancel: Option<Cancel>,
    /// Why the delegation was refused, for the row's tooltip.
    pub(crate) detail: Option<String>,
}

/// Opening the delegated thread, at its waiting request if it has one.
pub(crate) struct Open {
    pub(crate) child: ThreadId,
    pub(crate) decision: Option<DecisionId>,
    pub(crate) label: &'static str,
}

/// Cancelling the delegation, and its confirmation while it is asked.
pub(crate) struct Cancel {
    pub(crate) id: DelegationId,
    pub(crate) pending: bool,
    pub(crate) unavailable: bool,
    pub(crate) confirm: Option<(FocusHandle, FocusHandle)>,
}

/// The width a well gets in a pane `pane` wide, in a window `window` wide:
/// the conversation column less its gutters. The well is not indented
/// under the activity's strip: it lines up with the text column.
pub(crate) fn width_in(pane: Pixels, window: Pixels) -> Pixels {
    pane.min(column::WIDTH) - column::gutter(window) * 2.
}

pub(crate) fn draw(well: Well, cx: &App) -> AnyElement {
    view::well(well, cx)
}

#[cfg(test)]
mod tests {
    use gpui_kit::px;

    use super::{column, width_in};

    #[test]
    fn the_well_is_the_text_column_less_its_gutters() {
        // A wide window: the handoff's 720 reading width, as wide as the
        // column's text and the dock.
        assert_eq!(width_in(px(1000.), px(1280.)), px(720.));
        // A 670 window with its 206 sidebar: 464 less its two gutters.
        assert_eq!(
            width_in(px(464.), px(670.)),
            px(464.) - column::gutter(px(670.)) * 2.
        );
    }
}
