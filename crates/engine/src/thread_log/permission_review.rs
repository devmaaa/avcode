//! The latest saved entries that can change a waiting permission review.

use std::collections::HashMap;

use super::permission_sources::{Sources, changes_action};

const RECENT_TOOLS: usize = 512;
const NATIVE_OWNERS: usize = 64;
type Tool = (Option<String>, ToolCallId);

#[cfg(test)]
#[path = "permission_review/recheck_tests.rs"]
mod recheck_tests;
#[cfg(test)]
#[path = "permission_review/tests.rs"]
mod tests;

use super::super::retained_output::tool_update;
use avcode_events::{
    DelegationId, NativeSubagentItem, PermissionDescription, PermissionId, PermissionOptionKind,
    PermissionTarget, Seq, SubagentStatus, ThreadEvent, ThreadLogEntry, ToolCallId,
    ToolOutputRetention,
};

#[derive(Default)]
pub(super) struct Reviews {
    waiting: HashMap<PermissionId, Review>,
    recent: HashMap<Tool, Sources>,
    delegations: HashMap<ToolCallId, (DelegationId, Seq)>,
    native_titles: HashMap<String, Seq>,
    native_gaps: HashMap<String, Seq>,
    native_scopes: HashMap<String, (Seq, bool)>,
    ambiguity: Option<Seq>,
    opening: Option<Seq>,
    scope_start: Option<Seq>,
    mode: Option<Seq>,
    turnover: Option<Seq>,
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
    edit_changed: bool,
    contract_bound: bool,
    scope_start: Seq,
    closed: bool,
    issued: Option<Seq>,
}

impl Reviews {
    pub(super) fn observe_deferred_edit(&mut self, event: &ThreadEvent) {
        let Some((native, update)) = tool_update(event) else {
            return;
        };
        if !matches!(update.retention, Some(ToolOutputRetention::Edit(_))) {
            return;
        }
        for review in self.waiting.values_mut() {
            if review.owner.as_deref() == native && review.tool == update.id {
                review.edit_changed = true;
                review.issued = None;
            }
        }
    }

    pub(super) fn edit_changed(&self, id: &PermissionId) -> bool {
        self.waiting
            .get(id)
            .is_some_and(|review| review.edit_changed)
    }

    pub(super) fn turn_started(&mut self, start: Seq) {
        if self.opening == Some(start) {
            return;
        }
        self.clear_sources();
        for review in self.waiting.values_mut() {
            review.close_scope(start);
        }
        self.opening = Some(start);
        self.scope_start = Some(start);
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
        if self.observe_boundary(entry) {
            return;
        }
        self.observe_sources(entry);
        match &entry.event {
            ThreadEvent::DelegationRequested(request) => {
                if self.delegations.len() >= RECENT_TOOLS {
                    self.delegations.clear();
                    self.turnover = Some(seq);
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
                target,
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
                let native = subagent
                    .as_ref()
                    .and_then(|owner| self.native_scopes.get(owner));
                let scope_start = native.map_or(self.scope_start.unwrap_or(seq), |(at, _)| *at);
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
                        uncertain: self.turnover.is_some_and(|at| at >= scope_start),
                        edit_changed: false,
                        contract_bound: matches!(
                            target,
                            Some(PermissionTarget::Review {
                                description: PermissionDescription::Described { .. },
                                ..
                            })
                        ),
                        scope_start,
                        closed: native.is_some_and(|(_, closed)| *closed),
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
            _ => {}
        }
        self.observe_waiting(entry);
    }

    fn observe_waiting(&mut self, entry: &ThreadLogEntry) {
        let seq = entry.seq;
        for review in self.waiting.values_mut() {
            if !review.closed && review.concerns(&entry.event) {
                if review.contract_bound && changes_action(&entry.event) {
                    review.edit_changed = true;
                    review.issued = None;
                }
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

    fn observe_boundary(&mut self, entry: &ThreadLogEntry) -> bool {
        let seq = entry.seq;
        match &entry.event {
            event if event.opens_turn() => {
                self.turn_started(seq);
            }
            ThreadEvent::TurnEnd { .. } => {
                self.clear_sources();
                self.waiting.clear();
                self.opening = None;
                self.scope_start = Some(seq.next());
                return true;
            }
            ThreadEvent::HarnessSessionReset => {
                self.clear_sources();
                for review in self.waiting.values_mut() {
                    review.close_scope(seq);
                }
                self.scope_start = Some(seq.next());
                return true;
            }
            ThreadEvent::Subagent { id, status, .. } => self.native_boundary(id, *status, seq),
            ThreadEvent::DelegationRequested(request)
                if request.turn.0 != Seq(0) && self.opening != Some(request.turn.0) =>
            {
                return true;
            }
            ThreadEvent::NativeSubagentEntry {
                id,
                owning_turn_start,
                ..
            } => {
                if self
                    .native_scopes
                    .get(id)
                    .is_some_and(|(_, closed)| *closed)
                {
                    return true;
                }
                if owning_turn_start.is_some_and(|owner| self.opening != Some(owner)) {
                    return true;
                }
            }
            _ => {}
        }
        false
    }

    fn clear_sources(&mut self) {
        self.recent.clear();
        self.delegations.clear();
        self.native_titles.clear();
        self.native_gaps.clear();
        self.native_scopes.clear();
        self.ambiguity = None;
    }

    fn native_boundary(&mut self, owner: &str, status: SubagentStatus, seq: Seq) {
        let closed = matches!(
            status,
            SubagentStatus::Completed | SubagentStatus::Failed | SubagentStatus::Cancelled
        );
        if !closed && status != SubagentStatus::Started {
            return;
        }
        self.recent
            .retain(|(id, _), _| id.as_deref() != Some(owner));
        self.native_titles.remove(owner);
        self.native_gaps.remove(owner);
        if self.native_scopes.len() < NATIVE_OWNERS || self.native_scopes.contains_key(owner) {
            self.native_scopes.insert(owner.to_owned(), (seq, closed));
        } else {
            self.ambiguity = Some(seq);
        }
        for review in self
            .waiting
            .values_mut()
            .filter(|review| review.owner.as_deref() == Some(owner))
        {
            review.close_scope(seq);
        }
    }

    fn observe_sources(&mut self, entry: &ThreadLogEntry) {
        let event = &entry.event;
        let seq = entry.seq;
        self.scope_start.get_or_insert(seq);
        match event {
            ThreadEvent::PermissionModeChanged { .. } => self.mode = Some(seq),
            ThreadEvent::Unknown
            | ThreadEvent::LogEntryUnreadable
            | ThreadEvent::LogEntryTooLarge { .. } => self.ambiguity = Some(seq),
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
            self.turnover = Some(seq);
        }
        observe_tool(self.recent.entry(key).or_default(), seq, event);
    }

    pub(super) fn begin_scan(&self, id: &PermissionId, seq: Seq) -> Option<Scan> {
        let review = self.waiting.get(id)?;
        if review.requested != seq || review.closed || !review.uncertain {
            return None;
        }
        Some(Scan {
            since: review.scope_start,
            tool: (review.owner.clone(), review.tool.clone()),
            id: id.clone(),
            replay: Self {
                opening: self.opening.filter(|start| *start < review.scope_start),
                ..Self::default()
            },
        })
    }

    pub(super) fn finish_scan(&mut self, scan: &Scan) {
        let Some(supplier) = scan.replay.waiting.get(&scan.id) else {
            return;
        };
        let Some(review) = self
            .waiting
            .get_mut(&scan.id)
            .filter(|review| !review.closed)
        else {
            return;
        };
        let mode = review.sources.mode;
        review.sources.clone_from(&supplier.sources);
        review.sources.mode = review.sources.mode.or(mode);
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
        if let Some(title) = (!review.closed)
            .then_some(review)
            .and_then(|review| review.owner.as_ref())
            .and_then(|owner| self.native_titles.get(owner))
        {
            addresses.push(*title);
        }
        addresses.sort_unstable();
        addresses.dedup();
        let first = review.scope_start;
        let scoped_gap = review
            .owner
            .as_ref()
            .and_then(|owner| self.native_gaps.get(owner))
            .copied();
        let known = !review.closed
            && !review.uncertain
            && !review.edit_changed
            && review.sources.complete()
            && self.ambiguity.max(scoped_gap).is_none_or(|gap| gap < first);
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

    pub(super) fn revision(&self, id: &PermissionId, seq: Seq) -> Option<Seq> {
        let review = self
            .waiting
            .get(id)
            .filter(|review| review.requested == seq)?;
        Some(
            review
                .latest
                .max(review.last_grant_change)
                .max(self.ambiguity.unwrap_or(Seq(0))),
        )
    }

    pub(super) fn scope_start(&self, id: &PermissionId) -> Option<Seq> {
        self.waiting.get(id).map(|review| review.scope_start)
    }

    pub(super) fn issued(&mut self, id: &PermissionId, version: Option<Seq>) {
        if let Some(review) = self.waiting.get_mut(id) {
            review.issued = version;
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

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn issue_fixture_version(&mut self, id: &PermissionId) -> Option<Seq> {
        let seq = self.waiting.get(id)?.requested;
        let version = self.revision(id, seq);
        self.issued(id, version);
        version
    }

    pub(super) fn current(
        &self,
        id: &PermissionId,
        reviewed_through: Option<Seq>,
        _granting: bool,
    ) -> bool {
        let Some(version) = reviewed_through else {
            return false;
        };
        self.waiting.get(id).is_some_and(|review| {
            !review.closed
                && !review.edit_changed
                && review.issued == Some(version)
                && self.revision(id, review.requested) == Some(version)
        })
    }
}

impl Review {
    fn close_scope(&mut self, seq: Seq) {
        self.closed = true;
        self.issued = None;
        self.sources = Sources::default();
        self.delegation = None;
        self.latest = seq;
    }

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
