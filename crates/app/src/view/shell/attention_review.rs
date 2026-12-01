//! Reads only the named tool and permission out of replay for Needs you.

use avcode_events::{
    NativeSubagentItem, PendingPermissionSummary, PermissionTarget, RequestId, Seq, ThreadEvent,
    ThreadLogPage, ToolCall, ToolCallUpdate,
};

use crate::permission::{ReviewDetails, review_details, visible_controls};

#[derive(Default)]
pub(super) struct Review {
    pub(super) pending: Option<RequestId>,
    pub(super) before: Option<Seq>,
    scan: Scan,
    details: Option<ReviewDetails>,
    unavailable: bool,
}

#[derive(Default)]
struct Scan {
    call: Option<ToolCall>,
    update: Option<ToolCallUpdate>,
    permission: Option<(Option<PermissionTarget>, Option<String>)>,
    owner: Option<String>,
}

impl Review {
    pub(super) fn details(&self) -> Option<&ReviewDetails> {
        self.details.as_ref()
    }

    pub(super) fn unavailable(&self) -> bool {
        self.unavailable
    }

    pub(super) fn failed(&mut self) {
        self.pending = None;
        self.unavailable = true;
        self.scan = Scan::default();
    }

    pub(super) fn owner(&self) -> Option<&str> {
        self.scan.owner.as_deref()
    }

    pub(super) fn receive(&mut self, page: ThreadLogPage, summary: &PendingPermissionSummary) {
        self.pending = None;
        let mut past_turn = false;
        for entry in page.entries.into_iter().rev() {
            if entry.seq <= summary.seq && entry.event.opens_turn() {
                past_turn = true;
                break;
            }
            self.scan.event(entry.seq, entry.event, summary);
        }
        if (self.scan.call.is_some()
            && self.scan.permission.is_some()
            && (summary.subagent.is_none() || self.scan.owner.is_some()))
            || past_turn
            || page.older_before.is_none()
        {
            self.finish(summary);
        } else {
            self.before = page.older_before;
        }
    }

    fn finish(&mut self, summary: &PendingPermissionSummary) {
        self.pending = None;
        let Some((typed, grant)) = self.scan.permission.take() else {
            self.failed();
            return;
        };
        let mut call = self.scan.call.take();
        if let Some(call) = &mut call
            && let Some(update) = self.scan.update.take()
        {
            call.apply(&update);
        }
        let mut details = review_details(call.as_ref(), grant.as_deref(), typed.as_ref());
        details.title = None; // The summary supplies the title in a separate line.
        if self.scan.owner.is_none() {
            self.scan.owner = summary
                .subagent
                .as_deref()
                .map(|id| visible_controls(id).into_owned());
        }
        self.details = Some(details);
    }
}

impl Scan {
    fn event(&mut self, seq: Seq, event: ThreadEvent, summary: &PendingPermissionSummary) {
        match event {
            ThreadEvent::PermissionRequest {
                id,
                tool_call,
                subagent,
                grant,
                target,
                ..
            } if seq == summary.seq
                && id == summary.id
                && tool_call == summary.tool_call
                && subagent == summary.subagent =>
            {
                self.permission = Some((target, grant));
            }
            ThreadEvent::ToolCall(call) if summary.subagent.is_none() => self.call(call, summary),
            ThreadEvent::ToolCallUpdate(update) if summary.subagent.is_none() => {
                self.update(update, summary);
            }
            ThreadEvent::NativeSubagentEntry { id, item, .. }
                if Some(&id) == summary.subagent.as_ref() =>
            {
                match item {
                    NativeSubagentItem::ToolCall(call) => self.call(call, summary),
                    NativeSubagentItem::ToolCallUpdate(update) => self.update(update, summary),
                    _ => {}
                }
            }
            ThreadEvent::Subagent {
                id,
                title: Some(title),
                ..
            } if Some(&id) == summary.subagent.as_ref() && self.owner.is_none() => {
                self.owner = Some(visible_controls(&title).into_owned());
            }
            _ => {}
        }
    }

    fn call(&mut self, mut call: ToolCall, summary: &PendingPermissionSummary) {
        if call.id == summary.tool_call && self.call.is_none() {
            call.raw_output = None;
            self.call = Some(call);
        }
    }

    fn update(&mut self, mut update: ToolCallUpdate, summary: &PendingPermissionSummary) {
        if update.id != summary.tool_call || self.call.is_some() {
            return;
        }
        update.raw_output = None;
        match &mut self.update {
            Some(latest) => {
                latest.title = latest.title.take().or(update.title);
                latest.kind = latest.kind.or(update.kind);
                latest.content = latest.content.take().or(update.content);
                latest.locations = latest.locations.take().or(update.locations);
                latest.raw_input = latest.raw_input.take().or(update.raw_input);
            }
            None => self.update = Some(update),
        }
    }
}
