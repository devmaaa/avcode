use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use avcode_events::{DelegationId, DelegationState, Harness, ThreadSummary};
use gpui_kit::*;

use super::command::DelegationCommand;
use super::well::{Cancel, Controls, File, Open, Title, WellRow};
use crate::conversation::child_card;
use crate::conversation::row::Row;
use crate::conversation::turn::elapsed_label;
use crate::surface::TextureCard;
use crate::theme::tokens::StateKind;
use crate::thread::questions::DecisionId;
use crate::thread::{
    Item,
    delegation::{CardState, Delegation, refusal},
};
use crate::thread_index::agent::{self, Span};
use crate::view::WorkspaceView;

pub(super) struct Card<'a> {
    item: usize,
    id: &'a DelegationId,
    record: &'a Delegation,
    state: CardState,
    /// Whether the delegation can still be cancelled
    /// ([`Delegation::cancellable`]).
    cancellable: bool,
    /// The delegated thread's working span, once the app has its summary:
    /// the well's time comes from it, as the sidebar's and the shelf's do.
    child: Option<Span>,
}

/// The delegation record an item shows.
fn record_at<'a>(row: &'a Row<'_>, item: usize) -> Option<(&'a DelegationId, &'a Delegation)> {
    let Item::Delegation(id) = row.thread.items().get(item)? else {
        return None;
    };
    Some((id, row.thread.delegations.get(id)?))
}

/// A delegation of a cohort stays in its well, finished or not; a refused
/// one without a request shows while its state says so.
pub(in crate::conversation) fn visible(row: &Row<'_>, item: usize, cx: &App) -> bool {
    record_at(row, item).is_some_and(|(_, record)| {
        record.request.is_some()
            || card(row, item, cx).is_some_and(|card| card.state.stays_visible())
    })
}

/// One element per drawn delegation: a well under the first member of each
/// cohort's turn (the other members leave their place empty), and the
/// quiet note of a refusal that had no request.
pub(in crate::conversation) fn cards(
    row: &Row<'_>,
    visible: &[usize],
    expanded: &HashSet<usize>,
    window: &mut Window,
    cx: &mut App,
) -> HashMap<usize, AnyElement> {
    let mut drawn = HashMap::new();
    for &item in visible {
        let Some((_, record)) = record_at(row, item) else {
            continue;
        };
        let Some(request) = &record.request else {
            if let Some(card) = card(row, item, cx) {
                drawn.insert(item, refused(&card, window, cx).into_any_element());
            }
            continue;
        };
        let delegations = &row.thread.delegations;
        let Some(members) = delegations.well((request.cohort, request.turn)) else {
            continue;
        };
        let first = members
            .members
            .first()
            .and_then(|id| delegations.get(id))
            .and_then(|first| first.item);
        if first == Some(item) {
            let folded = expanded.contains(&item);
            drawn.insert(
                item,
                super::cohort::well(row, item, members, folded, window, cx),
            );
        }
    }
    drawn
}

/// A delegation the harness asked for and avcode refused before it had a
/// request of its own: the quiet refusal note, as before the well.
fn refused(card: &Card<'_>, window: &mut Window, cx: &mut App) -> TextureCard {
    let note = child_card::row_frame().child(crate::conversation::note::titled(
        // One tone for the mark, the word and the card's edge.
        crate::conversation::note::Kind::new("icons/circle-x.svg", StateKind::Failure),
        "Delegation refused",
        match &card.record.state {
            Some(DelegationState::Rejected { error }) => {
                Some(refusal(error, card.record.parent_mode).to_owned().into())
            }
            _ => None,
        },
        cx,
    ));
    child_card::group(
        [note.into_any_element()],
        Some(StateKind::Failure),
        window,
        cx,
    )
}

impl<'a> Card<'a> {
    /// The row of `record`, whose delegated thread is `child` when known.
    pub(super) fn of(
        id: &'a DelegationId,
        record: &'a Delegation,
        child: Option<&ThreadSummary>,
    ) -> Option<Self> {
        Some(Self {
            item: record.item?,
            id,
            record,
            state: record.card_state(child),
            cancellable: record.cancellable(child),
            child: child.map(agent::span),
        })
    }
}

fn card<'a>(row: &'a Row<'_>, item: usize, cx: &App) -> Option<Card<'a>> {
    let Item::Delegation(id) = row.thread.items().get(item)? else {
        return None;
    };
    let record = row.thread.delegations.get(id)?;
    let view = row.view.upgrade();
    let child = record
        .link
        .as_ref()
        .zip(view.as_ref())
        .and_then(|(link, view)| view.read(cx).delegation_summary(&link.child));
    let state = record.card_state(child);
    let cancellable = record.cancellable(child);
    Some(Card {
        item,
        id,
        record,
        state,
        cancellable,
        child: child.map(agent::span),
    })
}

impl Card<'_> {
    pub(super) fn well_row(&self, now: u64) -> WellRow {
        let request = self.record.request.as_ref();
        WellRow {
            item: self.item,
            title: Title::of(request.map_or("", |request| request.title.as_str())),
            harness: request.map_or(Harness::Unknown, |request| request.selection.harness),
            state: self.state,
            elapsed: elapsed_label(self.elapsed(now)),
            file: self.file(),
        }
    }

    /// The delegated thread's time as the sidebar shows it, or the
    /// request's own until the app knows the thread.
    fn elapsed(&self, now: u64) -> u64 {
        self.child
            .map_or_else(|| self.record.elapsed(now), |span| span.elapsed(now))
    }

    /// Whether the row offers Cancel: the parent's record still allows it,
    /// and the row does not show a thread whose turn is over.
    fn cancellable(&self) -> bool {
        self.cancellable
    }

    /// Whether the row's time moves while it is shown.
    pub(super) fn ticking(&self) -> bool {
        self.child
            .map_or(!self.record.settled(), |span| span.end.is_none())
    }

    /// The engine does not report which files a delegated thread works
    /// on, so no row names one yet.
    fn file(&self) -> Option<File> {
        None
    }

    pub(super) fn controls(&self, row: &Row<'_>, cx: &App) -> Controls {
        let Some(view) = row.view.upgrade() else {
            return Controls {
                open: None,
                cancel: None,
                detail: None,
            };
        };
        let view = view.read(cx);
        let child = self
            .record
            .link
            .as_ref()
            .and_then(|link| view.delegation_summary(&link.child));
        let (waiting, step) = child.map_or((None, None), |child| waiting(child, self.state, view));
        let open = self.record.link.as_ref().map(|link| Open {
            child: link.child.clone(),
            label: match waiting {
                Some(DecisionId::Question(_)) => "Open question",
                Some(DecisionId::Permission(_)) => "Review permission",
                None => "Open thread",
            },
            decision: waiting.clone(),
        });
        let detail = match &self.record.state {
            Some(DelegationState::Rejected { error }) => {
                Some(refusal(error, self.record.parent_mode).to_owned())
            }
            // Who stopped it: what the well can say beyond "Cancelled".
            _ if self.state == CardState::Cancelled => child
                .and_then(|child| child.last_turn_end?.origin)
                .and_then(stopped_by)
                .map(str::to_owned)
                .or(step),
            _ => step,
        };
        let control = view.delegation_control(row.tab, &DelegationCommand::Cancel(self.id.clone()));
        let confirm = self
            .cancellable()
            .then(|| view.cancel_delegation_confirmation(row.tab, self.id))
            .flatten()
            .map(|(keep, confirm)| (keep.clone(), confirm.clone()));
        let cancel = (self.cancellable() || control.pending).then(|| Cancel {
            id: self.id.clone(),
            pending: control.pending,
            unavailable: control.unavailable,
            confirm,
        });
        Controls {
            open,
            cancel,
            detail,
        }
    }
}

/// Who stopped a cancelled delegated thread.
fn stopped_by(origin: avcode_events::StopOrigin) -> Option<&'static str> {
    use avcode_events::StopOrigin::*;
    match origin {
        Person => Some("Cancelled in its own thread."),
        SubtreeStop => Some("Stopped with its parent's work."),
        CancelledDelegation => Some("Cancelled from its parent thread."),
        Unknown => None,
    }
}

/// The child's first waiting request (a question before a permission),
/// which opening it shows, and what it is doing for the row's tooltip: that
/// request's title, or its running tool's.
fn waiting(
    child: &ThreadSummary,
    state: CardState,
    view: &WorkspaceView,
) -> (Option<DecisionId>, Option<String>) {
    let visible = |title: &str| crate::permission::visible_controls(title).into_owned();
    if let Some(question) = child.pending_questions.first() {
        return (
            Some(DecisionId::Question(question.id.clone())),
            Some(visible(&question.title)),
        );
    }
    if let Some(permission) = child.pending_permissions.first() {
        return (
            Some(DecisionId::Permission(permission.id.clone())),
            Some(visible(&permission.title)),
        );
    }
    let step = (state == CardState::Working)
        .then(|| view.delegated_active_step(&child.info.id))
        .flatten();
    (None, step)
}

pub(super) fn now_ms() -> u64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    u64::try_from(now.as_millis()).unwrap_or(u64::MAX)
}
