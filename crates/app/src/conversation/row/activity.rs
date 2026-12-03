//! Turn groups expose ongoing native activity and permission requests.

use std::collections::{BTreeSet, HashSet};

use gpui_kit::component::button::Button;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::surface::StatusPill;
use crate::theme::scale::{column, space};
use crate::theme::tokens::{Palette, StateKind};
use crate::thread::{Item, activity::Activity};

use super::super::disclosure;
use super::{Row, delegation};

impl Row<'_> {
    pub(super) fn activity(
        &self,
        group: &Activity,
        expanded: &HashSet<usize>,
        open: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let palette = Palette::of(cx);
        let index = self.index;
        let tab = self.tab.clone();
        let view = self.view.clone();
        let native = self.native.map(str::to_owned);
        let label = self.activity_label(group);
        let button = Button::new(("disclose-activity", index));
        let button = if open {
            disclosure::line(button, open, None, label.clone(), cx)
        } else {
            super::strip::closed(button, label.clone(), cx)
        };
        let button = button
            .accessibility_label(format!("Turn activity. {label}"))
            .when(group.failed > 0, |button| {
                button.child(
                    StatusPill::new(StateKind::Failure, format!("{} failed", group.failed))
                        .icon("icons/circle-x.svg"),
                )
            })
            .on_click(move |_, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    if let Some(id) = &native {
                        this.toggle_native_item(&tab, id, index, true, cx);
                    } else {
                        this.toggle_activity(&tab, index, cx);
                    }
                });
            });
        let focused = self
            .focused_item
            .filter(|index| !open && group.items.contains(index));
        let visible = self.visible_activity(group, open, focused, cx);
        let mut cards = delegation::cards(self, &visible, expanded, window, cx);
        v_flex()
            .w_full()
            .items_start()
            .gap(space::XS)
            .child(if open {
                disclosure::pressed(("disclose-activity", index), button, cx)
            } else {
                super::strip::pressed(("disclose-activity", index), button, cx)
            })
            .child(
                // The activity is indented under its strip; a Recessed Well
                // spans the text column (its own module indents the rest).
                v_flex()
                    .w_full()
                    .gap(space::XS)
                    .children(visible.into_iter().filter_map(|index| {
                        if matches!(self.thread.items()[index], Item::Delegation(_)) {
                            return cards
                                .remove(&index)
                                .map(|card| self.reveal_anchor(index, card));
                        }
                        let row = Row { index, ..*self };
                        let key = ("activity-item", index);
                        Some(
                            self.reveal_anchor(
                                index,
                                // Stretched by the column, less the indent.
                                div()
                                    .ml(column::NOTE_INDENT)
                                    .id(key)
                                    .when(self.hit.is_some_and(|hit| hit.item == index), |row| {
                                        row.bg(palette.control.selected)
                                    })
                                    .child(window.with_element_namespace(key, |window| {
                                        row.render(
                                            &self.thread.items()[index],
                                            expanded.contains(&index),
                                            window,
                                            cx,
                                        )
                                    }))
                                    .into_any_element(),
                            ),
                        )
                    })),
            )
    }

    pub(super) fn empty_activity(&self, group: &Activity) -> bool {
        group.items.len() == group.native_markers
            && self.thread.native.in_group(self.index).is_empty()
    }

    /// The strip's words. A cohort of delegated threads is told by its
    /// Recessed Well under the strip, so the strip does not repeat it.
    fn activity_label(&self, group: &Activity) -> String {
        let native = &self.thread.native;
        let slots = native.in_group(self.index);
        let agents: usize = slots.iter().map(|&slot| native.at(slot).len()).sum();
        if agents == 0 {
            return group.label.clone();
        }
        let label = if agents == 1 {
            "1 subagent".into()
        } else {
            format!("{agents} subagents")
        };
        let launchers = slots
            .iter()
            .filter(|&&slot| native.replaces_tool(slot, &self.thread.items()[slot]))
            .count();
        if group.items.len() == group.native_markers + launchers {
            label
        } else {
            format!("{} · {label}", group.label)
        }
    }

    fn pending_tools(&self) -> impl Iterator<Item = usize> + '_ {
        let row = self.thread.timeline.row(self.index);
        self.thread.pending().filter_map(move |request| {
            self.native?;
            match self.thread.items()[request] {
                Item::Permission {
                    tool_call: Some(tool),
                    ..
                } if self.thread.timeline.row(tool) == row => Some(tool),
                _ => None,
            }
        })
    }

    pub(super) fn hidden(&self, index: usize) -> bool {
        match &self.thread.items()[index] {
            Item::Question {
                request, outcome, ..
            } => outcome.is_none() || (request.subagent.is_some() && self.native.is_none()),
            Item::Subagent { id, .. } => self.thread.native.slot(id) != Some(index),
            Item::Tool(call) => self.thread.delegations.for_tool(&call.id).is_some(),
            Item::Permission {
                subagent,
                tool_call,
                outcome,
                automatic,
                ..
            } => {
                subagent.is_some()
                    || (self.native.is_some() && tool_call.is_some())
                    // A request that still waits is the card by the composer;
                    // its line joins the history once it is answered.
                    || (self.native.is_none()
                        && self.running
                        && outcome.is_none()
                        && automatic.is_none())
            }
            _ => false,
        }
    }

    fn visible_activity(
        &self,
        group: &Activity,
        open: bool,
        focused: Option<usize>,
        cx: &App,
    ) -> Vec<usize> {
        if open {
            return group
                .items
                .iter()
                .copied()
                .filter(|&item| !self.hidden(item))
                .collect();
        }
        let sources = &self.thread.native;
        let cards = sources
            .in_group(self.index)
            .iter()
            .copied()
            .filter(|&slot| {
                sources
                    .at(slot)
                    .iter()
                    .any(|(id, _)| sources.get(id).is_some_and(|agent| agent.state().visible()))
            });
        let focused = focused.map(|item| match &self.thread.items()[item] {
            Item::Subagent { id, .. } => sources.slot(id).unwrap_or(item),
            _ => item,
        });
        group
            .important
            .iter()
            .copied()
            .chain(cards)
            .chain(
                group
                    .items
                    .iter()
                    .copied()
                    .filter(|&item| delegation::visible(self, item, cx)),
            )
            .chain(focused)
            .chain(self.pending_tools())
            .filter(|&item| !self.hidden(item))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
}
