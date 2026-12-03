//! The display position of each native subagent, including nested launches.

use std::collections::{HashMap, HashSet};

use avcode_events::ThreadEvent;

use super::{NativeSubagent, Thread};

#[derive(Debug, Default)]
pub(super) struct Placement {
    at: HashMap<usize, Vec<(String, usize)>>,
    slots: HashMap<String, usize>,
    groups: HashMap<usize, Vec<usize>>,
}

impl Placement {
    pub(super) fn at(&self, item: usize) -> &[(String, usize)] {
        self.at.get(&item).map_or(&[], Vec::as_slice)
    }

    pub(super) fn slot(&self, id: &str) -> Option<usize> {
        self.slots.get(id).copied()
    }

    pub(super) fn in_group(&self, item: usize) -> &[usize] {
        self.groups.get(&item).map_or(&[], Vec::as_slice)
    }

    fn build(thread: &Thread) -> Self {
        let agents = &thread.native.agents;
        let mut children = HashMap::<&str, Vec<&str>>::new();
        let mut roots = Vec::new();
        for id in &thread.native.order {
            let agent = &agents[id];
            if let Some(parent) = agent
                .parent
                .as_deref()
                .filter(|parent| agents.contains_key(*parent))
            {
                children.entry(parent).or_default().push(id);
            } else {
                roots.push(id);
            }
        }
        let mut placement = Self::default();
        // A malformed cycle has no root. Give it a visible entry point at the
        // first member in log order. The visited set breaks the back edge.
        for root in roots.into_iter().chain(&thread.native.order) {
            let slot = native_slot(thread, &agents[root]);
            let mut branch = vec![(root.as_str(), 0_usize)];
            while let Some((id, depth)) = branch.pop() {
                if placement.slots.contains_key(id) {
                    continue;
                }
                placement.slots.insert(id.to_owned(), slot);
                placement
                    .at
                    .entry(slot)
                    .or_default()
                    .push((id.to_owned(), depth));
                if let Some(children) = children.get(id) {
                    branch.extend(children.iter().rev().map(|&child| (child, depth + 1)));
                }
            }
        }
        for &slot in placement.at.keys() {
            if let Some(row) = thread.timeline.row(slot) {
                let group = thread.timeline.rows()[row];
                if thread.timeline.group(group).is_some() {
                    placement.groups.entry(group).or_default().push(slot);
                }
            }
        }
        placement
    }
}

fn native_slot(thread: &Thread, agent: &NativeSubagent) -> usize {
    let launch = agent
        .launch
        .as_ref()
        .and_then(|call| thread.tool_calls.get(call))
        .copied();
    if let Some(start) = agent.owning_turn_start {
        let first = thread
            .item_openings
            .partition_point(|&(seq, _)| seq < start);
        if thread.item_seq(first) == Some(start)
            && matches!(
                thread.items.get(first),
                Some(super::Item::User { .. } | super::Item::Engine { .. })
            )
        {
            let turn = first
                ..(first
                    + 1
                    + thread.items[first + 1..]
                        .iter()
                        .take_while(|item| {
                            !matches!(item, super::Item::User { .. } | super::Item::Engine { .. })
                        })
                        .count());
            return launch
                .filter(|slot| turn.contains(slot))
                .or_else(|| {
                    turn.clone().find(|item| {
                        thread.timeline.group(*item).is_some() && *item != agent.marker
                    })
                })
                .unwrap_or(first);
        }
    }
    launch.unwrap_or(agent.marker)
}

impl Thread {
    pub(in crate::thread) fn update_native_placement(&mut self, event: &ThreadEvent) {
        self.native.dirty.clear();
        let launch_arrived =
            matches!(event, ThreadEvent::ToolCall(call) if self.native.launches.contains(&call.id));
        if std::mem::take(&mut self.native.relocate) || launch_arrived {
            let placement = Placement::build(self);
            self.native.dirty.extend(
                self.native
                    .placement
                    .at
                    .keys()
                    .chain(placement.at.keys())
                    .filter(|&&slot| self.native.placement.at(slot) != placement.at(slot))
                    .copied(),
            );
            self.native.placement = placement;
            let groups = self
                .native
                .dirty
                .iter()
                .filter_map(|&slot| self.timeline.row(slot))
                .map(|row| self.timeline.rows()[row])
                .collect::<HashSet<_>>();
            for group in groups {
                self.timeline
                    .refresh_group(group, &self.items, &self.native);
            }
        }
        if !matches!(event, ThreadEvent::NativeSubagentEntry { .. })
            && let Some(slot) = self.native_owner(event).and_then(|id| self.native.slot(id))
        {
            self.native.dirty.insert(slot);
        }
        if matches!(event, ThreadEvent::TurnEnd { .. }) {
            self.native
                .dirty
                .extend(self.native.agents.iter().filter_map(|(id, agent)| {
                    agent
                        .settled_now
                        .then(|| self.native.placement.slot(id))
                        .flatten()
                }));
        }
    }

    pub(crate) fn native_dirty(&self) -> &HashSet<usize> {
        &self.native.dirty
    }
}
