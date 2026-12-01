use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use avcode_events::{DelegationId, DelegationResult, DelegationState, ThreadSummary, TurnId};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::command::DelegationCommand;
use crate::conversation::child_card::{self, Child};
use crate::conversation::row::Row;
use crate::conversation::turn::elapsed_label;
use crate::theme::scale::{column, space};
use crate::theme::tokens::{Palette, StateKind};
use crate::thread::questions::DecisionId;
use crate::thread::{
    Item,
    delegation::{CardState, Delegation, refusal},
};

use super::{folded_text, harness_label};

struct Card<'a> {
    item: usize,
    id: &'a DelegationId,
    record: &'a Delegation,
    child: Option<ThreadSummary>,
    state: CardState,
}

pub(in crate::conversation) fn visible(row: &Row<'_>, item: usize, cx: &App) -> bool {
    card(row, item, cx).is_some_and(|card| card.state.stays_visible())
}

pub(in crate::conversation) fn group_label(
    row: &Row<'_>,
    items: &[usize],
    cx: &App,
) -> Option<String> {
    let states: Vec<_> = items
        .iter()
        .filter_map(|&item| card(row, item, cx).map(|card| card.state))
        .collect();
    (!states.is_empty()).then(|| cohort_label(&states))
}

pub(in crate::conversation) fn cards(
    row: &Row<'_>,
    visible: &[usize],
    expanded: &HashSet<usize>,
    window: &Window,
    cx: &App,
) -> HashMap<usize, AnyElement> {
    cohorts(visible.iter().filter_map(|&item| card(row, item, cx)))
        .into_iter()
        .filter_map(|group| {
            let first = group.first()?.item;
            let edge = group
                .iter()
                .map(|card| tone(card.state))
                .find(|tone| *tone == StateKind::Attention)
                .or_else(|| {
                    (group.len() == 1 && tone(group[0].state) == StateKind::Failure)
                        .then_some(StateKind::Failure)
                });
            let rows = group
                .into_iter()
                .map(|card| {
                    card.body(row, expanded.contains(&card.item), cx)
                        .into_any_element()
                })
                .collect::<Vec<_>>();
            Some((
                first,
                child_card::group(rows, edge, window, cx).into_any_element(),
            ))
        })
        .collect()
}

fn cohorts<'a>(cards: impl Iterator<Item = Card<'a>>) -> Vec<Vec<Card<'a>>> {
    let mut groups = Vec::<Vec<_>>::new();
    let mut by_turn = HashMap::<TurnId, usize>::new();
    for card in cards {
        if let Some(request) = &card.record.request {
            let group = by_turn.entry(request.cohort).or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            groups[*group].push(card);
        } else {
            groups.push(vec![card]);
        }
    }
    groups
}

fn card<'a>(row: &'a Row<'_>, item: usize, cx: &App) -> Option<Card<'a>> {
    let Item::Delegation(id) = row.thread.items().get(item)? else {
        return None;
    };
    let record = row.thread.delegations.get(id)?;
    let child = record.link.as_ref().and_then(|link| {
        row.view
            .upgrade()?
            .read(cx)
            .delegation_summary(&link.child)
            .cloned()
    });
    let state = record.card_state(child.as_ref());
    Some(Card {
        item,
        id,
        record,
        child,
        state,
    })
}

fn cohort_label(states: &[CardState]) -> String {
    let count = states.len();
    let noun = if count == 1 { "thread" } else { "threads" };
    let mut counts = Vec::new();
    for &state in states {
        if let Some((_, count)) = counts.iter_mut().find(|(kind, _)| *kind == state) {
            *count += 1;
        } else {
            counts.push((state, 1));
        }
    }
    let counts = counts
        .into_iter()
        .map(|(state, count)| format!("{count} {}", state.label().to_lowercase()))
        .collect::<Vec<_>>()
        .join(", ");
    format!("{count} delegated {noun}: {counts}")
}

impl Card<'_> {
    fn body(&self, row: &Row<'_>, expanded: bool, cx: &App) -> Div {
        let Some(request) = &self.record.request else {
            return child_card::row_frame().child(crate::conversation::note::titled(
                // One tone for the mark, the word and the card's edge.
                crate::conversation::note::Kind::new("icons/circle-x.svg", StateKind::Failure),
                "Delegation refused",
                match &self.record.state {
                    Some(DelegationState::Rejected { error }) => {
                        Some(refusal(error, self.record.parent_mode).to_owned().into())
                    }
                    _ => None,
                },
                cx,
            ));
        };
        let elapsed = elapsed_label(self.record.elapsed(now_ms()));
        let metadata = format!(
            "{} · {} · {elapsed}",
            harness_label(request.selection.harness),
            request.selection.model
        );
        let group = SharedString::from(format!("delegation-card-{}", self.item));
        let needs_person = matches!(self.state, CardState::Asked | CardState::Waiting);
        let actions = self.actions(row, cx).map(|actions| {
            actions
                .when(!needs_person, |actions| {
                    actions
                        .opacity(0.)
                        .group_hover(group.clone(), |style| style.opacity(1.))
                })
                .into_any_element()
        });
        child_card::row_frame()
            .group(group)
            .child(child_card::content(
                Child {
                    mark: child_card::DELEGATED_MARK,
                    title: crate::permission::visible_controls(&request.title)
                        .into_owned()
                        .into(),
                    state: tone(self.state),
                    state_label: self.state.label().into(),
                    detail: Some(metadata.into()),
                    actions,
                },
                cx,
            ))
            .children(
                self.detail(row, expanded, cx)
                    .map(|detail| detail.pl(column::NOTE_INDENT)),
            )
    }

    fn detail(&self, row: &Row<'_>, expanded: bool, cx: &App) -> Option<Div> {
        let colors = Palette::of(cx);
        match self.record.state.as_ref() {
            Some(DelegationState::Rejected { error }) => Some(
                child_card::detail_line(refusal(error, self.record.parent_mode).to_owned(), cx)
                    .whitespace_normal(),
            ),
            Some(DelegationState::Settled { result }) => {
                Some(result_excerpt(row, self.item, result, expanded, cx))
            }
            _ => self
                .live_step(row, cx)
                .map(|title| child_card::detail_line(title, cx).text_color(colors.text.secondary)),
        }
    }

    fn live_step(&self, row: &Row<'_>, cx: &App) -> Option<String> {
        let child = self.child.as_ref()?;
        if let Some(question) = child.pending_questions.first() {
            return Some(crate::permission::visible_controls(&question.title).into_owned());
        }
        if let Some(permission) = child.pending_permissions.first() {
            return Some(crate::permission::visible_controls(&permission.title).into_owned());
        }
        if self.state == CardState::Working {
            return row
                .view
                .upgrade()?
                .read(cx)
                .delegated_active_step(&child.info.id);
        }
        None
    }

    fn actions(&self, row: &Row<'_>, cx: &App) -> Option<Div> {
        let operation = DelegationCommand::Cancel(self.id.clone());
        let view = row.view.upgrade()?;
        let state = view.read(cx).delegation_control(row.tab, &operation);
        let open = self.record.link.as_ref().and_then(|link| {
            let summary = self.child.as_ref()?;
            let child = link.child.clone();
            let permission = summary
                .pending_permissions
                .first()
                .map(|request| request.id.clone());
            let question = summary
                .pending_questions
                .first()
                .map(|request| request.id.clone());
            let (label, decision) = if let Some(question) = question {
                ("Open question", Some(DecisionId::Question(question)))
            } else if let Some(permission) = permission {
                (
                    "Review permission",
                    Some(DecisionId::Permission(permission)),
                )
            } else {
                ("Open thread", None)
            };
            let view = row.view.clone();
            Some(
                Button::new(("open-delegation", self.item))
                    .outline()
                    .small()
                    .label(label)
                    .accessibility_label(format!("{label} for {}", summary.title))
                    .on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.open_delegated_thread(&child, decision.clone(), window, cx);
                        });
                    }),
            )
        });
        let actions = h_flex()
            .flex_none()
            .flex_wrap()
            .gap(space::XS)
            .children(open);
        if self.state.can_cancel()
            && let Some((keep, confirm)) = view
                .read(cx)
                .cancel_delegation_confirmation(row.tab, self.id)
        {
            return Some(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(space::XS)
                    .child(actions)
                    .child(cancel_confirmation(
                        row,
                        self.id,
                        keep,
                        confirm,
                        state.unavailable,
                        cx,
                    )),
            );
        }
        let cancel = (self.state.can_cancel() || state.pending).then(|| {
            let view = row.view.clone();
            let parent = row.tab.clone();
            let item = self.item;
            let id = self.id.clone();
            Button::new(("cancel-delegation", self.item))
                .ghost()
                .small()
                .label(if state.pending {
                    "Cancelling…"
                } else {
                    "Cancel delegation"
                })
                .disabled(state.pending || state.unavailable)
                .accessibility_label(self.record.request.as_ref().map_or_else(
                    || "Cancel delegation".to_owned(),
                    |request| {
                        format!(
                            "Cancel delegation for {}",
                            crate::permission::visible_controls(&request.title)
                        )
                    },
                ))
                .on_click(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.ask_cancel_delegation(&parent, &id, item, window, cx);
                    });
                })
        });
        Some(actions.children(cancel))
    }
}

fn cancel_confirmation(
    row: &Row<'_>,
    id: &DelegationId,
    keep: &FocusHandle,
    confirm: &FocusHandle,
    unavailable: bool,
    cx: &App,
) -> Div {
    let parent = row.tab.clone();
    let id = id.clone();
    let view = row.view.clone();
    let keep_view = view.clone();
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .gap(space::XS)
        .child(
            div()
                .text_color(Palette::of(cx).text.secondary)
                .child("Cancel this delegation?"),
        )
        .child(
            Button::new("keep-delegation")
                .ghost()
                .small()
                .label("Keep")
                .track_focus(keep)
                .on_click(move |_, window, cx| {
                    let _ = keep_view.update(cx, |view, cx| view.keep_delegation(window, cx));
                }),
        )
        .child(
            Button::new("confirm-cancel-delegation")
                .outline()
                .small()
                .label("Confirm")
                .track_focus(confirm)
                .accessibility_label("Confirm cancellation of this delegation")
                .disabled(unavailable)
                .on_click(move |_, window, cx| {
                    let _ = view.update(cx, |view, cx| {
                        view.confirm_cancel_delegation(&parent, &id, window, cx);
                    });
                }),
        )
}

fn result_excerpt(
    row: &Row<'_>,
    item: usize,
    result: &DelegationResult,
    expanded: bool,
    cx: &App,
) -> Div {
    let tab = row.tab.clone();
    let view = row.view.clone();
    let disclosure = Button::new(("delegation-result", item)).on_click(move |_, _, cx| {
        let _ = view.update(cx, |this, cx| this.toggle_item(&tab, item, cx));
    });
    v_flex()
        .w_full()
        .gap(space::XS)
        .when(!result.excerpt.is_empty(), |area| {
            area.child(folded_text(
                &result.excerpt,
                "result",
                expanded,
                disclosure,
                cx,
            ))
        })
        .when(result.truncated, |area| {
            area.child(child_card::detail_line(
                "avcode recorded a shortened result.",
                cx,
            ))
        })
}

fn tone(state: CardState) -> StateKind {
    match state {
        CardState::Asked | CardState::Waiting => StateKind::Attention,
        CardState::Working | CardState::Starting | CardState::Stopping => StateKind::Working,
        CardState::Done => StateKind::Success,
        CardState::Failed | CardState::Refused => StateKind::Failure,
        CardState::Stopped | CardState::Cancelled => StateKind::Neutral,
    }
}

fn now_ms() -> u64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    u64::try_from(now.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::{CardState, cohort_label};

    #[test]
    fn cohort_label_counts_each_status_in_request_order() {
        assert_eq!(
            cohort_label(&[CardState::Working, CardState::Done, CardState::Working]),
            "3 delegated threads: 2 working, 1 done"
        );
    }
}
