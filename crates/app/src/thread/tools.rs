//! Reduces tool announcements and sparse updates by tool call identity.

use avcode_events::{ToolCall, ToolCallUpdate};

use super::{Applied, Item, Thread};

impl Thread {
    pub(super) fn announce_tool(&mut self, call: &ToolCall) -> Applied {
        if self.tool_calls.contains_key(&call.id) {
            return Applied::Skipped;
        }
        let index = self.items.len();
        let mut call = call.clone();
        if let Some(update) = self.early_updates.remove(&call.id) {
            apply_update(&mut call, &update);
        }
        self.tool_calls.insert(call.id.clone(), index);
        if let Some(permissions) = self.permissions_by_tool.get(&call.id) {
            for &permission in permissions {
                if let Some(Item::Permission {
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
        Applied::Changed(index)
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
    previous.title = update.title.clone().or(previous.title.take());
    previous.kind = update.kind.or(previous.kind);
    previous.content = update.content.clone().or(previous.content.take());
    previous.locations = update.locations.clone().or(previous.locations.take());
    previous.raw_input = update.raw_input.clone().or(previous.raw_input.take());
    previous.raw_output = update.raw_output.clone().or(previous.raw_output.take());
    if !previous.status.is_some_and(|status| status.is_finished())
        || update.status.is_some_and(|status| status.is_finished())
    {
        previous.status = update.status.or(previous.status);
    }
}
