//! The latest saved entries that can change a waiting permission review.

use std::collections::HashMap;

use super::permission_sources::Sources;

const RECENT_TOOLS: usize = 512;
const NATIVE_OWNERS: usize = 64;
type Tool = (Option<String>, ToolCallId);

#[cfg(test)]
#[path = "permission_review/tests.rs"]
mod tests;

use avcode_events::{
    DelegationId, NativeSubagentItem, PermissionId, PermissionOptionKind, Seq, ThreadEvent,
    ThreadLogEntry, ToolCallId,
};

#[derive(Default)]
pub(super) struct Reviews {
    waiting: HashMap<PermissionId, Review>,
    recent: HashMap<Tool, Sources>,
    delegations: HashMap<ToolCallId, (DelegationId, Seq)>,
    native_titles: HashMap<String, Seq>,
    native_gaps: HashMap<String, Seq>,
    ambiguity: Option<Seq>,
    opening: Option<Seq>,
    since: Option<Seq>,
    mode: Option<Seq>,
    evicted: bool,
}

struct Review {
    tool: ToolCallId,
    owner: Option<String>,
    delegation: Option<DelegationId>,
    grant: Option<String>,
    receives_grant: bool,
    last_grant_change: Seq,
    requested: Seq,
    latest: Seq,
    sources: Sources,
    uncertain: bool,
    tried_scan: bool,
    issued: Option<Option<Seq>>,
}

impl Reviews {
    pub(super) fn turn_started(&mut self, start: Seq) {
        self.opening = Some(start);
        self.since.get_or_insert(start);
    }

    pub(super) fn observe_entries(&mut self, entries: &[ThreadLogEntry]) {
        let mut entries = entries.iter().peekable();
        while let Some(entry) = entries.next() {
            if matches!((&entry.event, entries.peek().map(|next| &next.event)),
                (ThreadEvent::PermissionRequest { id, .. },
                Some(ThreadEvent::PermissionResolved { id: next, .. })) if id == next)
            {
                entries.next();
            } else {
                self.observe(entry);
            }
        }
    }

    pub(super) fn observe(&mut self, entry: &ThreadLogEntry) {
        let seq = entry.seq;
        self.observe_sources(entry);
        match &entry.event {
            ThreadEvent::DelegationRequested(request) => {
                if self.delegations.len() >= RECENT_TOOLS {
                    self.delegations.clear();
                }
                self.delegations
                    .insert(request.tool_call.clone(), (request.id.clone(), seq));
            }
            ThreadEvent::PermissionRequest {
                id,
                tool_call,
                options,
                grant,
                subagent,
                ..
            } => {
                let receives_grant = grant.is_some()
                    && options
                        .iter()
                        .any(|option| option.kind == PermissionOptionKind::AllowOnce);
                if receives_grant {
                    self.grant_changed(grant.as_deref(), seq);
                }
                let key = (subagent.clone(), tool_call.clone());
                let mut sources = self.recent.get(&key).cloned().unwrap_or_default();
                let delegation = self
                    .delegations
                    .get(tool_call)
                    .filter(|_| subagent.is_none());
                sources.delegation = delegation.map(|(_, at)| *at);
                sources.mode = self.mode.filter(|_| delegation.is_some());
                self.waiting.insert(
                    id.clone(),
                    Review {
                        tool: tool_call.clone(),
                        owner: subagent.clone(),
                        delegation: delegation.map(|(id, _)| id.clone()),
                        grant: grant.clone(),
                        receives_grant,
                        last_grant_change: seq,
                        requested: seq,
                        latest: seq,
                        sources,
                        uncertain: self.evicted,
                        tried_scan: false,
                        issued: None,
                    },
                );
                return;
            }
            ThreadEvent::PermissionResolved { id, .. } => {
                if let Some(review) = self
                    .waiting
                    .remove(id)
                    .filter(|review| review.receives_grant)
                {
                    self.grant_changed(review.grant.as_deref(), seq);
                }
                return;
            }
            ThreadEvent::TurnEnd { .. } => {
                self.waiting.clear();
                self.opening = None;
                return;
            }
            _ => {}
        }
        for review in self.waiting.values_mut() {
            if review.concerns(&entry.event) {
                review.latest = seq;
                observe_tool(&mut review.sources, seq, &entry.event);
                match &entry.event {
                    ThreadEvent::DelegationRequested(request) => {
                        review.delegation = Some(request.id.clone());
                        review.sources.delegation = Some(seq);
                        review.sources.mode = self.mode;
                    }
                    ThreadEvent::DelegatedThreadLinked(_) => review.sources.linked = Some(seq),
                    ThreadEvent::DelegationChanged { .. } => review.sources.changed = Some(seq),
                    ThreadEvent::PermissionModeChanged { .. } => review.sources.mode = Some(seq),
                    _ => {}
                }
            }
        }
    }

    fn observe_sources(&mut self, entry: &ThreadLogEntry) {
        let event = &entry.event;
        let seq = entry.seq;
        self.since.get_or_insert(seq);
        if event.opens_turn() {
            self.opening = Some(seq);
        }
        match event {
            ThreadEvent::PermissionModeChanged { .. } => self.mode = Some(seq),
            ThreadEvent::Unknown
            | ThreadEvent::LogEntryUnreadable
            | ThreadEvent::LogEntryTooLarge { .. }
            | ThreadEvent::HarnessSessionReset => self.ambiguity = Some(seq),
            ThreadEvent::NativeTimelineGap { id, .. }
            | ThreadEvent::NativeSubagentEntry {
                id,
                item: NativeSubagentItem::Unknown,
                ..
            } => {
                if id.is_empty() || self.native_gaps.len() == NATIVE_OWNERS {
                    self.ambiguity = Some(seq);
                } else {
                    self.native_gaps.insert(id.clone(), seq);
                }
            }
            ThreadEvent::Subagent {
                id, title: Some(_), ..
            } if self.native_titles.len() < NATIVE_OWNERS => {
                self.native_titles.insert(id.clone(), seq);
            }
            _ => {}
        }
        let Some(key) = tool_key(event) else { return };
        if self.recent.len() == RECENT_TOOLS && !self.recent.contains_key(&key) {
            self.recent.clear();
            self.evicted = true;
        }
        observe_tool(self.recent.entry(key).or_default(), seq, event);
    }

    pub(super) fn begin_scan(&mut self, id: &PermissionId, seq: Seq) -> Option<Scan> {
        let review = self.waiting.get_mut(id)?;
        if review.requested != seq
            || review.tried_scan
            || (!review.uncertain && review.sources.first().is_some())
        {
            return None;
        }
        review.tried_scan = true;
        Some(Scan {
            since: self.since?,
            tool: (review.owner.clone(), review.tool.clone()),
            id: id.clone(),
            replay: Self::default(),
        })
    }

    pub(super) fn finish_scan(&mut self, scan: &Scan) {
        let Some(supplier) = scan.replay.waiting.get(&scan.id) else {
            return;
        };
        let Some(review) = self.waiting.get_mut(&scan.id) else {
            return;
        };
        review.sources.clone_from(&supplier.sources);
        review.uncertain = false;
        self.ambiguity = self.ambiguity.max(scan.replay.ambiguity);
    }

    pub(super) fn evidence(
        &self,
        id: &PermissionId,
        seq: Seq,
    ) -> Option<(Vec<Seq>, Option<Seq>, usize)> {
        let review = self
            .waiting
            .get(id)
            .filter(|review| review.requested == seq)?;
        let mut addresses = review.sources.addresses();
        addresses.push(seq);
        if let Some(title) = review
            .owner
            .as_ref()
            .and_then(|owner| self.native_titles.get(owner))
        {
            addresses.push(*title);
        }
        addresses.sort_unstable();
        addresses.dedup();
        let first = self.opening.into_iter().chain(review.sources.first()).min();
        let scoped_gap = review
            .owner
            .as_ref()
            .and_then(|owner| self.native_gaps.get(owner))
            .copied();
        let known = !review.uncertain
            && review.sources.complete()
            && self
                .ambiguity
                .max(scoped_gap)
                .is_none_or(|gap| Some(gap) < first);
        let other_waiting = review.grant.as_ref().map_or(0, |grant| {
            self.waiting
                .iter()
                .filter(|(other, review)| {
                    *other != id && review.receives_grant && review.grant.as_ref() == Some(grant)
                })
                .count()
        });
        Some((
            addresses,
            known.then(|| review.latest.max(review.last_grant_change)),
            other_waiting,
        ))
    }

    pub(super) fn issued(&mut self, id: &PermissionId, version: Option<Seq>) {
        if let Some(review) = self.waiting.get_mut(id) {
            review.issued = Some(version);
        }
    }

    fn grant_changed(&mut self, grant: Option<&str>, seq: Seq) {
        if let Some(grant) = grant {
            for review in self
                .waiting
                .values_mut()
                .filter(|review| review.grant.as_deref() == Some(grant))
            {
                review.last_grant_change = seq;
            }
        }
    }

    pub(super) fn current(
        &self,
        id: &PermissionId,
        reviewed_through: Option<Seq>,
        granting: bool,
    ) -> bool {
        self.waiting.get(id).is_some_and(|review| {
            if let Some(issued) = review.issued {
                return issued.is_some()
                    && reviewed_through == issued
                    && issued == Some(review.latest.max(review.last_grant_change));
            }
            let reviewed = reviewed_through.unwrap_or(review.requested);
            reviewed >= review.latest && (!granting || reviewed >= review.last_grant_change)
        })
    }
}

impl Review {
    fn concerns(&self, event: &ThreadEvent) -> bool {
        match event {
            ThreadEvent::ToolCall(call) => self.root_tool(&call.id),
            ThreadEvent::ToolCallUpdate(update) => self.root_tool(&update.id),
            ThreadEvent::ProposedPlanChunk { id, .. } => self.root_tool(id),
            ThreadEvent::NativeSubagentEntry { id, item, .. } => self.native_entry(id, item),
            ThreadEvent::Subagent { id, .. } | ThreadEvent::NativeTimelineGap { id, .. } => {
                id.is_empty() || self.owner.as_ref() == Some(id)
            }
            ThreadEvent::DelegationRequested(request) => self.root_tool(&request.tool_call),
            ThreadEvent::DelegatedThreadLinked(link) => {
                self.delegation.as_ref() == Some(&link.delegation)
            }
            ThreadEvent::DelegationChanged { delegation, .. } => {
                self.delegation.as_ref() == Some(delegation)
            }
            ThreadEvent::PermissionModeChanged { .. } => true,
            ThreadEvent::Unknown
            | ThreadEvent::LogEntryUnreadable
            | ThreadEvent::LogEntryTooLarge { .. }
            | ThreadEvent::HarnessSessionReset => true,
            _ => false,
        }
    }

    fn root_tool(&self, tool: &ToolCallId) -> bool {
        self.owner.is_none() && &self.tool == tool
    }

    fn native_entry(&self, owner: &str, item: &NativeSubagentItem) -> bool {
        if owner.is_empty() && matches!(item, NativeSubagentItem::Unknown) {
            return true;
        }
        self.owner.as_deref() == Some(owner)
            && match item {
                NativeSubagentItem::ToolCall(call) => call.id == self.tool,
                NativeSubagentItem::ToolCallUpdate(update) => update.id == self.tool,
                NativeSubagentItem::ProposedPlanChunk { id, .. } => id == &self.tool,
                NativeSubagentItem::Unknown => true,
                _ => false,
            }
    }
}

fn tool_key(event: &ThreadEvent) -> Option<Tool> {
    let (owner, id) = match event {
        ThreadEvent::ToolCall(call) => (None, &call.id),
        ThreadEvent::ToolCallUpdate(update) => (None, &update.id),
        ThreadEvent::ProposedPlanChunk { id, .. } => (None, id),
        ThreadEvent::NativeSubagentEntry { id, item, .. } => {
            let tool = match item {
                NativeSubagentItem::ToolCall(call) => &call.id,
                NativeSubagentItem::ToolCallUpdate(update) => &update.id,
                NativeSubagentItem::ProposedPlanChunk { id, .. } => id,
                _ => return None,
            };
            (Some(id.clone()), tool)
        }
        _ => return None,
    };
    Some((owner, id.clone()))
}

fn observe_tool(sources: &mut Sources, seq: Seq, event: &ThreadEvent) {
    match event {
        ThreadEvent::ToolCall(call) => sources.open(seq, call.status),
        ThreadEvent::ToolCallUpdate(update) => sources.update(seq, update),
        ThreadEvent::ProposedPlanChunk { .. } => sources.plan(seq),
        ThreadEvent::NativeSubagentEntry { item, .. } => match item {
            NativeSubagentItem::ToolCall(call) => sources.open(seq, call.status),
            NativeSubagentItem::ToolCallUpdate(update) => sources.update(seq, update),
            NativeSubagentItem::ProposedPlanChunk { .. } => sources.plan(seq),
            _ => {}
        },
        _ => {}
    }
}

pub(super) struct Scan {
    pub(super) since: Seq,
    tool: Tool,
    id: PermissionId,
    replay: Reviews,
}

impl Scan {
    pub(super) fn observe(&mut self, entry: &ThreadLogEntry) {
        let event = &entry.event;
        let keep = match event {
            ThreadEvent::PermissionRequest { id, .. } => id == &self.id,
            ThreadEvent::DelegationRequested(request) => {
                self.tool.0.is_none() && request.tool_call == self.tool.1
            }
            _ => tool_key(event).is_none_or(|tool| tool == self.tool),
        };
        if keep {
            self.replay.observe(entry);
        }
    }

    pub(super) fn gap(&mut self, at: Seq) {
        self.replay.ambiguity = self.replay.ambiguity.max(Some(at));
    }
}
