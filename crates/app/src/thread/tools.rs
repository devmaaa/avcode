//! Reduces tool announcements and sparse updates by tool call identity.

use avcode_events::{ToolCall, ToolCallContent, ToolCallId, ToolCallUpdate, ToolStatus};

use super::{Applied, Item, Thread};

impl Thread {
    pub(super) fn append_proposed_plan(&mut self, id: &ToolCallId, text: &str) -> Applied {
        let Some(&index) = self.tool_calls.get(id) else {
            return Applied::Skipped;
        };
        let Some(Item::Tool(call)) = self.items.get_mut(index) else {
            return Applied::Skipped;
        };
        if call.status.is_finished() {
            return Applied::Skipped;
        }
        call.status = ToolStatus::InProgress;
        *self.revisions.entry(index).or_default() += 1;
        if let Some(ToolCallContent::Text { text: plan }) = call.content.last_mut() {
            plan.push_str(text);
        } else {
            call.content
                .push(ToolCallContent::Text { text: text.into() });
        }
        Applied::Changed(index)
    }
    pub(super) fn announce_tool(&mut self, call: &ToolCall) -> Applied {
        let index = self.items.len();
        let mut call = call.clone();
        if let Some(update) = self.early_updates.remove(&call.id) {
            apply_update(&mut call, &update);
        }
        self.tool_calls.insert(call.id.clone(), index);
        if let Some(permissions) = self.permissions_by_tool.get(&call.id) {
            for &permission in permissions {
                if self.pending.contains(&permission)
                    && let Some(Item::Permission {
                        tool_call,
                        subagent: None,
                        ..
                    }) = self.items.get_mut(permission)
                {
                    *tool_call = Some(index);
                }
            }
        }
        self.push(Item::Tool(call))
    }

    pub(super) fn update_tool(&mut self, update: &ToolCallUpdate) -> Applied {
        let Some(&index) = self.tool_calls.get(&update.id) else {
            match self.early_updates.get_mut(&update.id) {
                Some(previous) => merge(previous, update),
                None => {
                    self.early_updates.insert(update.id.clone(), update.clone());
                }
            }
            return Applied::Other;
        };
        if let Some(Item::Tool(call)) = self.items.get_mut(index) {
            apply_update(call, update);
        }
        if update.content.is_some() || update.terminal_patch.is_some() {
            // Views keyed by the revision (a prepared diff) start over
            // instead of comparing the content at every paint.
            *self.revisions.entry(index).or_default() += 1;
        }
        Applied::Changed(index)
    }

    /// The tool whose full content is saved at `seq`.
    pub(crate) fn saved_content_item(&self, seq: avcode_events::Seq) -> Option<usize> {
        self.items.iter().rposition(
            |item| matches!(item, Item::Tool(call) if call.payload.content_at == Some(seq)),
        )
    }

    pub(crate) fn permissions_changed_by(&self, index: usize) -> &[usize] {
        let Some(Item::Tool(call)) = self.items.get(index) else {
            return &[];
        };
        self.permissions_by_tool
            .get(&call.id)
            .map_or(&[], Vec::as_slice)
    }
}

fn apply_update(call: &mut ToolCall, update: &ToolCallUpdate) {
    let status = call.status;
    call.apply(update);
    if status.is_finished() && !call.status.is_finished() {
        call.status = status;
    }
}

fn merge(previous: &mut ToolCallUpdate, update: &ToolCallUpdate) {
    previous.payload.edit_versions_omitted |= update.payload.edit_versions_omitted;
    previous.title = update.title.clone().or(previous.title.take());
    previous.kind = update.kind.or(previous.kind);
    if update.content.is_some() {
        if update.terminal_patch.is_none() {
            previous.terminal_patch = None;
        }
        previous.content.clone_from(&update.content);
        previous.payload.content_at = update.payload.content_at;
    }
    if let Some(patch) = &update.terminal_patch {
        if let Some(earlier) = &mut previous.terminal_patch {
            earlier.follow(patch);
        } else {
            previous.terminal_patch = Some(patch.clone());
        }
    }
    previous.locations = update.locations.clone().or(previous.locations.take());
    if update.raw_input.is_some() || update.payload.raw_input_bytes.is_some() {
        previous.raw_input.clone_from(&update.raw_input);
        previous.payload.raw_input_bytes = update.payload.raw_input_bytes;
        previous.payload.raw_input_at = update.payload.raw_input_at;
    }
    if update.raw_output.is_some() || update.payload.raw_output_bytes.is_some() {
        previous.raw_output.clone_from(&update.raw_output);
        previous.payload.raw_output_bytes = update.payload.raw_output_bytes;
    }
    if !previous.status.is_some_and(|status| status.is_finished())
        || update.status.is_some_and(|status| status.is_finished())
    {
        previous.status = update.status.or(previous.status);
    }
}
