//! A Recessed Well assembled from what the thread keeps about its cohort
//! ([`crate::thread::delegation::index`]): the header from the kept counts
//! (a well of up to six reads its rows, one pill each), and the body's
//! window by arithmetic over the kept order. A folded well reads only the
//! counts and its unfinished members; an open one, besides, the rows in its
//! window. Nothing here grows with the thread's delegation history.

use gpui_kit::*;

use super::card::{Card, now_ms};
use super::well::{self, CONFIRM, PILLS, Rows, Tally};
use crate::conversation::row::Row;
use crate::thread::delegation::index::Well;
use crate::thread::delegation::{CardState, Delegation};
use crate::view::WorkspaceView;

/// The well of `members`, drawn under `key`'s item.
pub(super) fn well(
    row: &Row<'_>,
    key: usize,
    members: &Well,
    folded: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let scroll = well::scroll(key, window, cx);
    let view = row.view.upgrade();
    let view = view.as_ref().map(|view| view.read(cx));
    let (now, pane) = view.map_or_else(
        || (now_ms(), window.viewport_size().width),
        |view| (view.seconds_now(), view.pane_width(window)),
    );
    let delegations = &row.thread.delegations;
    let state = |id| {
        let record = delegations.get(id)?;
        Some(record.card_state(child(record, view)))
    };
    let tally = tally(members, view, row);
    let overlaps = well::overlaps(
        members
            .unfinished
            .iter()
            .filter_map(state)
            .map(|state| (state, None)),
    );
    let grid = well::Grid::of(well::width_in(pane, window.viewport_size().width));
    // A folded well shows its header alone: no row is placed or built.
    let (rows, slice, drawn) = if folded {
        (Rows::default(), well::Slice::default(), Vec::new())
    } else {
        let order = members.order(delegations, |record| order_key(record, view));
        let tall = members
            .unfinished
            .iter()
            .filter(|id| {
                view.is_some_and(|view| view.cancel_delegation_confirmation(row.tab, id).is_some())
            })
            .filter_map(|id| order.at.get(id).map(|&at| (at, CONFIRM)))
            .collect();
        let rows = Rows::new(order.ids.len(), grid.pitch(false, false), tall);
        let slice = well::slice(&rows, &scroll);
        // Only the rows in the body's window are built.
        let drawn: Vec<_> = order
            .ids
            .get(slice.rows.clone())
            .unwrap_or_default()
            .iter()
            .filter_map(|id| {
                let record = delegations.get(id)?;
                let card = Card::of(id, record, child(record, view))?;
                if card.ticking() {
                    view.inspect(|view| view.shows_seconds());
                }
                Some((card.well_row(now), card.controls(row, cx)))
            })
            .collect();
        (rows, slice, drawn)
    };
    well::work::well(drawn.len(), rows.count);
    well::draw(
        well::Well {
            key,
            tally,
            overlaps,
            rows,
            drawn,
            slice,
            scroll,
            folded,
            grid,
            owner: well::Owner {
                view: row.view.clone(),
                tab: row.tab.clone(),
            },
        },
        cx,
    )
}

/// The header's counts: every row's state in the one order for a well of
/// up to six; the kept counts and the unfinished members' states for a
/// longer one.
fn tally(members: &Well, view: Option<&WorkspaceView>, row: &Row<'_>) -> Tally {
    let delegations = &row.thread.delegations;
    let state = |id| {
        let record = delegations.get(id)?;
        Some(record.card_state(child(record, view)))
    };
    if members.members.len() <= PILLS {
        let order = members.order(delegations, |record| order_key(record, view));
        let states: Vec<_> = order.ids.iter().filter_map(state).collect();
        return Tally::of(&states);
    }
    let mut tally = Tally::default();
    tally.add(CardState::Done, members.done);
    tally.add(CardState::Failed, members.failed);
    tally.add(CardState::Cancelled, members.quiet);
    for state in members.unfinished.iter().filter_map(state) {
        tally.add(state, 1);
    }
    tally
}

fn child<'a>(
    record: &Delegation,
    view: Option<&'a WorkspaceView>,
) -> Option<&'a avcode_events::ThreadSummary> {
    record
        .link
        .as_ref()
        .zip(view)
        .and_then(|(link, view)| view.delegation_summary(&link.child))
}

/// A member's place in the one order of a cohort: its thread's creation
/// time and id ([`crate::thread_index::cohort_order`]).
fn order_key(record: &Delegation, view: Option<&WorkspaceView>) -> Option<(u64, String)> {
    let child = child(record, view)?;
    Some((child.created_at_ms, child.info.id.0.clone()))
}
