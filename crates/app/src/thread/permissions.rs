//! Permission requests and mode changes in the thread reducer.

use avcode_events::{
    PermissionId, PermissionMode, PermissionOption, PermissionOutcome, PermissionResolver,
    PermissionTarget, Seq, ToolCall, ToolCallId,
};

use super::{Applied, AutomaticPermission, Item, ModeChange, Thread};

impl Thread {
    pub(super) fn request_permission(
        &mut self,
        id: &PermissionId,
        tool_call: &ToolCallId,
        options: &[PermissionOption],
        grant: Option<&str>,
        target: Option<&PermissionTarget>,
    ) -> Applied {
        if self.permissions.contains_key(id) {
            return Applied::Skipped;
        }
        self.permissions.insert(id.clone(), self.items.len());
        self.permissions_by_tool
            .entry(tool_call.clone())
            .or_default()
            .push(self.items.len());
        self.pending.insert(self.items.len());
        self.push(Item::Permission {
            id: id.clone(),
            tool_call: self.tool_calls.get(tool_call).copied(),
            options: options.to_vec(),
            outcome: None,
            grant: grant.map(str::to_owned),
            target: target.cloned(),
            automatic: None,
            subagent: None,
        })
    }

    pub(crate) fn pending_permission(&self, id: &PermissionId) -> Option<&Item> {
        let index = self.permissions.get(id)?;
        self.pending.contains(index).then(|| &self.items[*index])
    }

    pub(crate) fn permission_tool(&self, id: &PermissionId) -> Option<&ToolCall> {
        let Item::Permission {
            subagent,
            tool_call,
            ..
        } = self.pending_permission(id)?
        else {
            return None;
        };
        let (items, index) = if let Some(owner) = subagent {
            let timeline = &self.native.get(owner)?.timeline;
            (timeline.items(), timeline.permission_position(id)?.1?)
        } else {
            (self.items(), (*tool_call)?)
        };
        match items.get(index)? {
            Item::Tool(call) => Some(call),
            _ => None,
        }
    }

    pub(crate) fn permission_input_precedes_history(&self, id: &PermissionId) -> bool {
        if !self.turn_start.is_some_and(|start| {
            matches!(
                self.items.get(start),
                Some(Item::HistoryNotice(super::replay::HistoryNotice::Continued))
            )
        }) {
            return false;
        }
        let Some(Item::Permission { target, .. }) = self.pending_permission(id) else {
            return false;
        };
        let exact = matches!(
            target,
            Some(
                PermissionTarget::CommandLine { .. }
                    | PermissionTarget::Path { .. }
                    | PermissionTarget::NetworkHost { .. }
            )
        );
        !exact && self.permission_tool(id).is_none()
    }

    pub(super) fn resolve_permission(
        &mut self,
        id: &PermissionId,
        outcome: &PermissionOutcome,
        by: PermissionResolver,
    ) -> Applied {
        let Some(&index) = self.permissions.get(id) else {
            return Applied::Skipped;
        };
        let Some(Item::Permission {
            options,
            outcome: answer,
            automatic,
            ..
        }) = self.items.get_mut(index)
        else {
            return Applied::Skipped;
        };
        if answer.is_some() {
            return Applied::Skipped;
        }
        self.pending.remove(&index);
        *answer = Some(outcome.clone());
        *automatic = AutomaticPermission::new(by, outcome, options, self.mode.effective);
        Applied::Changed(index)
    }

    pub(super) fn settle_permissions(&mut self) {
        for index in std::mem::take(&mut self.pending) {
            if let Some(Item::Permission { outcome, .. }) = self.items.get_mut(index) {
                *outcome = Some(PermissionOutcome::Cancelled);
            }
        }
    }

    pub(super) fn wait_for_mode(&mut self, requested: PermissionMode) -> Applied {
        self.waiting_mode = Some(requested);
        Applied::Other
    }

    pub(super) fn apply_mode(&mut self, mode: ModeChange) -> Applied {
        self.mode = mode;
        self.waiting_mode = None;
        if self.last_seq == Some(Seq::FIRST) && mode.requested == mode.effective {
            Applied::Other
        } else {
            self.push(Item::PermissionMode(mode))
        }
    }
}
