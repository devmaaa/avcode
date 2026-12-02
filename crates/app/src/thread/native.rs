//! Native timelines are projections of the owning thread's log.

use std::collections::{BTreeSet, HashMap, HashSet};

use avcode_events::{
    NativeSubagentItem, NativeTimelineGapReason, PermissionId, QuestionDeclineReason, Seq,
    StopReason, SubagentStatus, ThreadEvent, ToolCallId, ToolStatus,
};

use super::{Applied, Item, Thread};

mod placement;
mod summary;
pub(crate) use summary::State;
use summary::Totals;

#[derive(Debug, Default)]
pub(crate) struct NativeTimelines {
    agents: HashMap<String, NativeSubagent>,
    order: Vec<String>,
    placement: placement::Placement,
    launches: HashSet<ToolCallId>,
    relocate: bool,
    dirty: HashSet<usize>,
    // The root keeps the authoritative pending queue. Its native requests
    // reference permission rows in the timelines that actually used the tool.
    requests: HashMap<PermissionId, String>,
}

#[derive(Debug)]
pub(crate) struct NativeSubagent {
    pub(crate) timeline: Thread,
    pub(crate) parent: Option<String>,
    launch: Option<ToolCallId>,
    pub(crate) title: String,
    status: SubagentStatus,
    ended_with_turn: Option<State>,
    continues: bool,
    marker: usize,
    owning_turn_start: Option<Seq>,
    pub(crate) gap: Option<NativeTimelineGapReason>,
    unknown_entry: Option<Seq>,
    announced: bool,
    has_entries: bool,
    latest_text: Option<usize>,
    open_calls: BTreeSet<(bool, usize)>,
    totals: Option<Totals>,
    pub(crate) changed: Option<usize>,
    pub(crate) settled_now: bool,
}

impl NativeTimelines {
    pub(crate) fn has_background(&self) -> bool {
        self.agents.values().any(|agent| agent.continues)
    }

    pub(crate) fn get(&self, id: &str) -> Option<&NativeSubagent> {
        self.agents.get(id)
    }

    pub(crate) fn order(&self) -> &[String] {
        &self.order
    }

    pub(crate) fn at(&self, item: usize) -> &[(String, usize)] {
        self.placement.at(item)
    }

    pub(crate) fn in_group(&self, item: usize) -> &[usize] {
        self.placement.in_group(item)
    }

    pub(crate) fn replaces_tool(&self, index: usize, item: &Item) -> bool {
        !self.at(index).is_empty() && matches!(item, Item::Tool(call) if call.content.is_empty())
    }

    pub(crate) fn slot(&self, id: &str) -> Option<usize> {
        self.placement.slot(id)
    }

    /// Settles each timeline's changed text, as the root settles its own.
    pub(super) fn settle_text(&mut self) -> Vec<(String, Vec<usize>)> {
        let mut settled: Vec<_> = self
            .agents
            .iter_mut()
            .map(|(id, agent)| (id.clone(), agent.timeline.settle_text()))
            .filter(|(_, rows)| !rows.is_empty())
            .collect();
        settled.sort_unstable();
        settled
    }
}

impl NativeSubagent {
    fn new(thread: Thread, marker: usize) -> Self {
        Self {
            timeline: thread,
            parent: None,
            launch: None,
            title: "Native subagent".to_owned(),
            status: SubagentStatus::Unknown,
            ended_with_turn: None,
            continues: false,
            marker,
            owning_turn_start: None,
            gap: None,
            unknown_entry: None,
            announced: false,
            has_entries: false,
            latest_text: None,
            open_calls: BTreeSet::new(),
            totals: None,
            changed: None,
            settled_now: false,
        }
    }

    pub(crate) fn partial(&self) -> bool {
        !self.announced || !self.has_entries
    }

    pub(super) fn permission_gap(&self) -> bool {
        self.gap.is_some()
            || self
                .unknown_entry
                .is_some_and(|seq| self.owning_turn_start.is_none_or(|start| seq >= start))
    }

    fn apply_lifecycle(&mut self, lifecycle: Lifecycle<'_>, time: u64) {
        let finished = summary::finished(self.status) || self.ended_with_turn.is_some();
        self.announced = true;
        self.changed = None;
        self.settled_now = false;
        if finished && !summary::finished(lifecycle.status) {
            return;
        }
        if let Some(title) = lifecycle.title.filter(|title| !title.trim().is_empty()) {
            self.title = title.to_owned();
        }
        if lifecycle.status != SubagentStatus::Unknown {
            self.status = lifecycle.status;
        }
        if summary::finished(self.status) {
            self.continues = false;
            self.ended_with_turn = None;
        }
        if !finished && summary::finished(self.status) {
            self.settled_now = true;
            self.settle(time);
        }
    }

    fn record(&mut self, event: &ThreadEvent, seq: Seq, time: u64) {
        self.has_entries |= !matches!(event, ThreadEvent::Unknown);
        self.reduce(event, seq, time);
        if matches!(
            event,
            ThreadEvent::MessageChunk { .. } | ThreadEvent::ThoughtChunk { .. }
        ) {
            self.latest_text = self.changed;
        }
        if let Some(index) = self.changed
            && let Item::Tool(call) = &self.timeline.items()[index]
        {
            self.open_calls.remove(&(false, index));
            self.open_calls.remove(&(true, index));
            match call.status {
                ToolStatus::Pending => self.open_calls.insert((false, index)),
                ToolStatus::InProgress => self.open_calls.insert((true, index)),
                _ => false,
            };
            if summary::finished(self.status) {
                self.update_totals();
            }
        }
    }

    fn reduce(&mut self, event: &ThreadEvent, seq: Seq, time: u64) {
        self.changed = match self.timeline.apply_timed(event, time) {
            Applied::Changed(index) => Some(index),
            _ => None,
        };
        self.timeline.note_openings(seq);
    }

    fn settle(&mut self, time: u64) {
        self.timeline.turn_start = None;
        self.changed =
            self.timeline
                .timeline
                .settle(time, &self.timeline.items, &self.timeline.native);
        self.timeline.answers.reset_at(self.timeline.items.len());
        self.update_totals();
    }

    fn end_with_turn(&mut self, state: State, time: u64) {
        if summary::finished(self.status) || self.ended_with_turn.is_some() {
            self.settled_now = false;
            return;
        }
        self.ended_with_turn = Some(state);
        self.timeline.settle_permissions();
        self.settled_now = true;
        self.settle(time);
    }

    fn update_totals(&mut self) {
        self.totals = Some(Totals::from_items(&self.timeline.items));
    }
}

#[derive(Clone, Copy)]
struct Lifecycle<'a> {
    status: SubagentStatus,
    title: Option<&'a str>,
    parent: Option<&'a str>,
    launch: Option<&'a ToolCallId>,
}

impl Thread {
    pub(super) fn end_native_turn(&mut self, reason: StopReason, detail: Option<&str>, time: u64) {
        let state = if reason.is_interrupted(detail) {
            State::Interrupted
        } else {
            State::Stopped
        };
        for agent in self.native.agents.values_mut() {
            if agent.continues
                && !matches!(
                    reason,
                    StopReason::Cancelled | StopReason::Interrupted | StopReason::Failed
                )
            {
                continue;
            }
            agent.continues = false;
            agent.end_with_turn(state, time);
        }
    }

    fn ensure_native(&mut self, id: &str, time: u64) -> bool {
        if self.native.agents.contains_key(id) {
            return false;
        }
        let marker = self.items.len();
        let mut thread = Self::new(self.id.clone());
        thread.timeline.start_native(time);
        thread.turn_start = Some(0);
        let agent = NativeSubagent::new(thread, marker);
        self.items.push(Item::Subagent {
            id: id.to_owned(),
            title: agent.title.clone(),
            status: agent.status,
        });
        self.timeline.update(marker, &self.items, &self.native);
        self.native.relocate = true;
        self.native.order.push(id.to_owned());
        self.native.agents.insert(id.to_owned(), agent);
        true
    }

    pub(super) fn apply_native(&mut self, event: &ThreadEvent, time: u64) -> Option<Applied> {
        match event {
            ThreadEvent::Subagent {
                id,
                status,
                title,
                parent,
                tool_call,
            } => self.announce_native(
                id,
                Lifecycle {
                    status: *status,
                    title: title.as_deref(),
                    parent: parent.as_deref(),
                    launch: tool_call.as_ref(),
                },
                time,
            ),
            ThreadEvent::NativeSubagentEntry {
                id,
                item,
                owning_turn_start,
            } => self.record_native_activity(id, item, *owning_turn_start, time),
            ThreadEvent::NativeWorkContinues { ids } => {
                for id in ids {
                    if let Some(agent) = self.native.agents.get_mut(id) {
                        agent.continues = true;
                        agent.ended_with_turn = None;
                    }
                }
                Some(Applied::Other)
            }
            ThreadEvent::NativeTimelineGap { id, reason } => {
                self.ensure_native(id, time);
                let agent = self.native.agents.get_mut(id)?;
                agent.gap = Some(*reason);
                if *reason == NativeTimelineGapReason::DriverDisconnected && agent.continues {
                    agent.continues = false;
                    agent.end_with_turn(State::Interrupted, time);
                }
                agent.changed = None;
                Some(Applied::Changed(agent.marker))
            }
            ThreadEvent::QuestionRequested { .. } => self.request_native_question(event, time),
            ThreadEvent::QuestionResolved { id, .. } => {
                let seq = self.last_seq?;
                if let Some(owner) = self.question_owner(id).map(str::to_owned)
                    && let Some(agent) = self.native.agents.get_mut(&owner)
                {
                    agent.reduce(event, seq, time);
                }
                self.apply_question(event)
            }
            ThreadEvent::QuestionDeclined {
                subagent: Some(owner),
                reason,
                harness,
                host,
            } => self.record_question_decline(owner, *reason, harness, host.as_deref(), time),
            ThreadEvent::PermissionRequest {
                id,
                subagent: Some(owner),
                ..
            } => self.request_native_permission(id, owner, event, time),
            ThreadEvent::PermissionResolved { id, .. } => {
                let seq = self.last_seq?;
                let owner = self.native.requests.get(id)?;
                let agent = self.native.agents.get_mut(owner)?;
                agent.timeline.mode = self.mode;
                agent.reduce(event, seq, time);
                Some(self.apply_event(event))
            }
            _ => None,
        }
    }

    fn request_native_question(&mut self, event: &ThreadEvent, time: u64) -> Option<Applied> {
        let ThreadEvent::QuestionRequested { id, question } = event else {
            return None;
        };
        let seq = self.last_seq?;
        let owner = question.subagent.as_deref()?;
        if self.has_question_request(id) {
            return Some(Applied::Skipped);
        }
        self.ensure_native(owner, time);
        let prior = self.questions.outcome_without_request(id).cloned();
        let agent = self.native.agents.get_mut(owner)?;
        if let Some(outcome) = prior {
            agent.reduce(
                &ThreadEvent::QuestionResolved {
                    id: id.clone(),
                    outcome,
                },
                seq,
                time,
            );
        }
        let mut local = question.clone();
        local.subagent = None;
        agent.reduce(
            &ThreadEvent::QuestionRequested {
                id: id.clone(),
                question: local,
            },
            seq,
            time,
        );
        self.apply_question(event)
    }

    fn record_question_decline(
        &mut self,
        owner: &str,
        reason: QuestionDeclineReason,
        harness: &str,
        host: Option<&str>,
        time: u64,
    ) -> Option<Applied> {
        let seq = self.last_seq?;
        let new = self.ensure_native(owner, time);
        let agent = self.native.agents.get_mut(owner)?;
        agent.record(
            &ThreadEvent::QuestionDeclined {
                reason,
                harness: harness.to_owned(),
                host: host.map(str::to_owned),
                subagent: None,
            },
            seq,
            time,
        );
        Some(if new {
            Applied::Changed(agent.marker)
        } else {
            Applied::Other
        })
    }

    fn record_native_activity(
        &mut self,
        id: &str,
        item: &NativeSubagentItem,
        owning_turn_start: Option<Seq>,
        time: u64,
    ) -> Option<Applied> {
        let seq = self.last_seq?;
        let new = self.ensure_native(id, time);
        let open_turn = self.turn_start.and_then(|index| self.item_seq(index));
        let agent = self.native.agents.get_mut(id)?;
        if agent.owning_turn_start.is_none() && owning_turn_start.is_some() {
            agent.owning_turn_start = owning_turn_start;
            self.native.relocate = true;
        }
        if new && owning_turn_start.is_some() && owning_turn_start != open_turn {
            agent.end_with_turn(State::Stopped, time);
        }
        if matches!(item, NativeSubagentItem::Unknown) {
            agent.unknown_entry = self.last_seq;
        }
        agent.record(&ThreadEvent::from(item.clone()), seq, time);
        Some(if new {
            Applied::Changed(agent.marker)
        } else {
            Applied::Other
        })
    }

    fn announce_native(
        &mut self,
        id: &str,
        lifecycle: Lifecycle<'_>,
        time: u64,
    ) -> Option<Applied> {
        self.ensure_native(id, time);
        let agent = self.native.agents.get_mut(id)?;
        if let Some(parent) = lifecycle
            .parent
            .filter(|parent| Some(*parent) != agent.parent.as_deref())
        {
            agent.parent = Some(parent.to_owned());
            self.native.relocate = true;
        }
        if let Some(launch) = lifecycle
            .launch
            .filter(|call| Some(*call) != agent.launch.as_ref())
        {
            agent.launch = Some(launch.clone());
            self.native.launches.insert(launch.clone());
            self.native.relocate = true;
        }
        agent.apply_lifecycle(lifecycle, time);
        self.items[agent.marker] = Item::Subagent {
            id: id.to_owned(),
            title: agent.title.clone(),
            status: agent.status,
        };
        Some(Applied::Changed(agent.marker))
    }

    fn request_native_permission(
        &mut self,
        id: &PermissionId,
        owner: &str,
        event: &ThreadEvent,
        time: u64,
    ) -> Option<Applied> {
        let seq = self.last_seq?;
        if self.permissions.contains_key(id) {
            return Some(Applied::Skipped);
        }
        self.ensure_native(owner, time);
        self.native.requests.insert(id.clone(), owner.to_owned());
        let agent = self.native.agents.get_mut(owner)?;
        if let Applied::Changed(item) = agent.timeline.apply_event(event) {
            agent
                .timeline
                .timeline
                .update(item, &agent.timeline.items, &agent.timeline.native);
            agent.changed = Some(item);
        }
        agent.timeline.note_openings(seq);
        let applied = self.apply_event(event);
        if let Applied::Changed(index) = applied
            && let Item::Permission {
                subagent,
                tool_call,
                ..
            } = &mut self.items[index]
        {
            *subagent = Some(owner.to_owned());
            *tool_call = None;
        }
        Some(applied)
    }

    pub(crate) fn native_owner(&self, event: &ThreadEvent) -> Option<&str> {
        match event {
            ThreadEvent::QuestionRequested { id, .. }
            | ThreadEvent::QuestionResolved { id, .. } => self.question_owner(id),
            ThreadEvent::Subagent { id, .. }
            | ThreadEvent::NativeSubagentEntry { id, .. }
            | ThreadEvent::NativeTimelineGap { id, .. }
            | ThreadEvent::QuestionDeclined {
                subagent: Some(id), ..
            } => self
                .native
                .agents
                .get_key_value(id)
                .map(|(id, _)| id.as_str()),
            ThreadEvent::PermissionRequest { id, .. }
            | ThreadEvent::PermissionResolved { id, .. } => {
                self.native.requests.get(id).map(String::as_str)
            }
            _ => None,
        }
    }

    pub(super) fn settle_native_permissions(&mut self) {
        for index in &self.pending {
            if let Item::Permission {
                subagent: Some(id), ..
            } = &self.items[*index]
                && let Some(agent) = self.native.agents.get_mut(id)
            {
                agent.timeline.settle_permissions();
            }
        }
    }
}

#[cfg(test)]
mod tests;
