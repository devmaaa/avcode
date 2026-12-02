//! Reads the thread index for the Agents trigger and the visible shelf rows.

use avcode_events::ThreadId;
use gpui_kit::*;

use super::super::WorkspaceView;
use crate::composer::bar_view::{Pill, pill};
use crate::composer::deck::agents;
use crate::composer::dock::bar::Fold;
use crate::composer::dock::shelf::{AgentMark, Pick, Row, Shelf, step};
use crate::surface::harness_mark;
use crate::{sidebar_status, thread_index};

impl WorkspaceView {
    fn agent_family(&self) -> Option<(&ThreadId, &thread_index::Family)> {
        #[cfg(feature = "snapshots")]
        self.dock
            .agent_family_lookups
            .set(self.dock.agent_family_lookups.get() + 1);
        let open = self.active.as_ref()?;
        let root = self.shell.families.parent_of(open).unwrap_or(open);
        Some((root, self.shell.families.of(root)?))
    }

    pub(in crate::view) fn agent_shelf_count(&self) -> usize {
        self.agent_family()
            .map_or(0, |(_, family)| family.len() + 1)
    }

    pub(in crate::view) fn agent_at(&self, index: usize) -> Option<&ThreadId> {
        let (root, family) = self.agent_family()?;
        if index == 0 {
            Some(root)
        } else {
            family.children().nth(index - 1)
        }
    }

    pub(crate) fn agent_shelf_row(&self, index: usize) -> Option<(Row, bool)> {
        let id = self.agent_at(index)?;
        let summary = self.summary(id)?;
        #[cfg(feature = "snapshots")]
        self.dock
            .agent_rows_built
            .set(self.dock.agent_rows_built.get() + 1);
        let title = if summary.delegated_harness.is_some() {
            thread_index::agent_title(&summary.title)
        } else {
            Some(crate::permission::visible_controls(&thread_index::title(summary)).into_owned())
        };
        let harness = harness_mark::harness_of(summary);
        let state = (index > 0).then(|| self.agent_state(summary));
        let detail = if index == 0 {
            "Parent".into()
        } else {
            let harness = crate::conversation::delegation::harness_label(harness);
            if thread_index::agent::ticking(summary) {
                self.shows_seconds();
            }
            let elapsed = thread_index::agent::elapsed(summary, self.seconds_now());
            format!(
                "{harness} · {}",
                crate::conversation::turn::elapsed_label(elapsed)
            )
        };
        let row = Row {
            selected: self.active.as_ref() == Some(id),
            agent: Some(AgentMark {
                status: sidebar_status::Status::of(summary),
                state,
                harness,
                untitled: title.is_none(),
            }),
            ..Row::plain(
                format!("agent-{}", id.0),
                title.unwrap_or_else(|| thread_index::UNTITLED_AGENT.into()),
                detail,
                Pick::Thread(id.clone()),
            )
        };
        Some((row, self.dock.agent_row.as_ref() == Some(id)))
    }

    pub(in crate::view) fn step_agent(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some((root, family)) = self.agent_family() else {
            return;
        };
        let current = self.dock.agent_row.as_ref().and_then(|id| {
            if id == root {
                Some(0)
            } else {
                family.position(id).map(|index| index + 1)
            }
        });
        if let Some(index) = step(current, family.len() + 1, down) {
            self.dock.agent_row = self.agent_at(index).cloned();
            self.dock
                .agent_scroll
                .scroll_to_item(index, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    pub(crate) fn pick_agent(
        &mut self,
        id: &ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shown_shelf() != Some(Shelf::Agents) || self.summary(id).is_none() {
            return;
        }
        let Some((root, _)) = self.agent_family() else {
            return;
        };
        if id != root && self.shell.families.parent_of(id) != Some(root) {
            return;
        }
        self.close_shelf(window, cx);
        self.select_thread(id, window, cx);
    }

    /// Keep the count and the words for attention even on a narrow dock.
    pub(in crate::view) fn agents_pill(
        &self,
        fold: Fold,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let (_, family) = self.agent_family()?;
        let (count, waiting) = (family.len(), family.waiting());
        let label = agents::trigger(count, waiting, fold.mode);
        let accessible = agents::trigger_spoken(count, waiting);
        Some(
            pill(
                Pill {
                    id: "thread-agents",
                    icon: "icons/git-branch.svg",
                    tint: None,
                    label: label.into(),
                    detail: None,
                    show_label: true,
                    open: self.shown_shelf() == Some(Shelf::Agents),
                    enabled: true,
                    tooltip: accessible.clone(),
                    accessible,
                    focus: self.dock.agents_trigger.clone(),
                    attention: waiting > 0,
                },
                cx,
            )
            .map(|pill| {
                pill.on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_shelf(Shelf::Agents, window, cx);
                }))
            })
            .into_any_element(),
        )
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn snapshot_agents_work(&self) -> (usize, usize) {
        (
            self.dock.agent_family_lookups.get(),
            self.dock.agent_rows_built.get(),
        )
    }
}
