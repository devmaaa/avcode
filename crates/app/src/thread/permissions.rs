//! Permission requests and mode changes in the thread reducer.

use avcode_events::{
    PermissionId, PermissionMode, PermissionOption, PermissionOptionKind, PermissionOutcome,
    PermissionResolver, PermissionTarget, Seq, ThreadEvent, ToolCall, ToolCallId,
};

use super::{Applied, AutomaticPermission, Item, ModeChange, Thread};

impl Thread {
    /// A permission request, its answer, or a request declined at the
    /// waiting limit; `None` for any other event.
    pub(super) fn apply_permission(&mut self, event: &ThreadEvent) -> Option<Applied> {
        Some(match event {
            ThreadEvent::PermissionRequest {
                id,
                tool_call,
                options,
                grant,
                target,
                ..
            } => self.request_permission(id, tool_call, options, grant.as_deref(), target.as_ref()),
            ThreadEvent::PermissionResolved { id, outcome, by } => {
                self.resolve_permission(id, outcome, *by)
            }
            ThreadEvent::PermissionDeclinedAtLimit { .. } => self.decline_at_limit(),
            _ => return None,
        })
    }

    fn request_permission(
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
        self.permission_revision = self.last_seq;
        self.decisions.take();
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
        self.permission_tool_version(id).map(|(_, call)| call)
    }

    pub(crate) fn permission_tool_version(&self, id: &PermissionId) -> Option<(usize, &ToolCall)> {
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
            Item::Tool(call) => Some((index, call)),
            _ => None,
        }
    }

    pub(crate) fn other_requests_for_grant(&self, id: &PermissionId, key: &str) -> usize {
        let matching = self.decisions().grants.get(key).copied().unwrap_or(0);
        let this_matches = matches!(self.pending_permission(id),
            Some(Item::Permission { grant: Some(grant), options, .. }) if grant == key
                && options.iter().any(|option| option.kind == PermissionOptionKind::AllowOnce)
        );
        matching.saturating_sub(usize::from(this_matches))
    }

    /// Older pages from this turn can still hold the named call or an early update.
    pub(crate) fn permission_call_before_window(&self, id: &PermissionId) -> bool {
        (self.permission_position(id).is_none() || self.pending_permission(id).is_some())
            && self.turn_start.is_some_and(|start| {
                matches!(
                    self.items.get(start),
                    Some(Item::HistoryNotice(super::replay::HistoryNotice::Continued))
                )
            })
    }

    pub(crate) fn permission_history_changed(&self, first: Seq) -> bool {
        self.pending.iter().next().is_some() && self.permission_gap.is_some_and(|gap| gap >= first)
    }

    /// A missing entry from this turn could contain an early input update.
    /// Gaps before its opening do not affect this request.
    pub(crate) fn permission_call_gap(&self, id: &PermissionId) -> bool {
        let Some(Item::Permission {
            subagent,
            tool_call,
            ..
        }) = self.pending_permission(id)
        else {
            return true;
        };
        let from = self
            .turn_start
            .into_iter()
            .chain(*tool_call)
            .min()
            .and_then(|start| self.item_seq(start));
        self.permission_gap.is_some_and(|gap| Some(gap) >= from)
            || subagent
                .as_deref()
                .and_then(|owner| self.native.get(owner))
                .is_some_and(|agent| agent.permission_gap())
    }

    fn resolve_permission(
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
        self.permission_revision = self.last_seq;
        self.decisions.take();
        *answer = Some(outcome.clone());
        *automatic = AutomaticPermission::new(by, outcome, options, self.mode.effective);
        Applied::Changed(index)
    }

    pub(super) fn settle_permissions(&mut self) {
        if !self.pending.is_empty() {
            self.permission_revision = self.last_seq;
            self.decisions.take();
        }
        for index in std::mem::take(&mut self.pending) {
            if let Some(Item::Permission { outcome, .. }) = self.items.get_mut(index) {
                *outcome = Some(PermissionOutcome::Cancelled);
            }
        }
    }

    /// One line per turn counts the requests refused at the waiting limit.
    fn decline_at_limit(&mut self) -> Applied {
        if let Some(index) = self.declined
            && let Some(Item::PermissionsDeclined(count)) = self.items.get_mut(index)
        {
            *count += 1;
            return Applied::Changed(index);
        }
        self.declined = Some(self.items.len());
        self.push(Item::PermissionsDeclined(1))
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
