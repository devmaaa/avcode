//! Limits durable progress for a tool independently of its provider's final result.

use std::sync::Arc;

use avcode_events::{
    TerminalPatch, ThreadEvent, ToolCallId, ToolCallUpdate, ToolOutputRetention, ToolStatus,
};

use crate::event_delivery::serialized_size;

const PROGRESS_BYTES: usize = 512 * 1024;
pub(crate) const PATCH_BYTES: usize = 8 * 1024;
pub(crate) const OUTPUT_CAPPED: &str =
    "avcode reached the live output limit. The displayed output may be incomplete.";

/// Keeps just the newest unsaved replacement, separately from the preview budget.
#[derive(Debug, Default)]
pub(crate) struct EditProgress {
    budget: ProgressBudget,
    pending: Option<Arc<ToolCallUpdate>>,
}

impl EditProgress {
    pub(crate) fn update(&mut self, mut update: ToolCallUpdate) -> ToolCallUpdate {
        if !self.budget.capped() && self.budget.charge(serialized_size(&update) + 48) {
            return update;
        }
        let id = update.id.clone();
        if let Some(pending) = &self.pending {
            update.content = update.content.or_else(|| pending.content.clone());
            update.raw_input = update.raw_input.or_else(|| pending.raw_input.clone());
            update.raw_output = update.raw_output.or_else(|| pending.raw_output.clone());
            update.locations = update.locations.or_else(|| pending.locations.clone());
            update.title = update.title.or_else(|| pending.title.clone());
            update.kind = update.kind.or(pending.kind);
        }
        let pending = Arc::new(update);
        self.pending = Some(pending.clone());
        let mut notice = ToolCallUpdate::new(id);
        if self.budget.mark_capped() {
            notice.payload.edit_versions_omitted = true;
        }
        notice.retention = Some(ToolOutputRetention::Edit(pending));
        notice
    }

    pub(crate) fn take(&mut self) -> Option<ToolCallUpdate> {
        self.pending.take().map(Arc::unwrap_or_clone)
    }
}

#[derive(Debug, Default)]
pub(crate) struct ProgressBudget {
    saved: usize,
    announced: bool,
}

impl ProgressBudget {
    pub(crate) fn save(&mut self, event: ThreadEvent, events: &mut Vec<ThreadEvent>) {
        let size = serialized_size(&event);
        if self.charge(size) {
            events.push(event);
        } else if self.mark_capped() {
            events.push(ThreadEvent::EngineNotice {
                text: OUTPUT_CAPPED.into(),
            });
        }
    }

    pub(crate) fn charge(&mut self, size: usize) -> bool {
        if self.announced || self.saved.saturating_add(size) > PROGRESS_BYTES {
            return false;
        }
        self.saved += size;
        true
    }

    pub(crate) fn mark_capped(&mut self) -> bool {
        !std::mem::replace(&mut self.announced, true)
    }

    pub(crate) fn capped(&self) -> bool {
        self.announced
    }

    pub(crate) fn terminal(
        &mut self,
        id: &ToolCallId,
        mut retain_bytes: usize,
        mut text: &str,
        events: &mut Vec<ThreadEvent>,
    ) {
        loop {
            let length = text.floor_char_boundary(text.len().min(PATCH_BYTES));
            let mut update = ToolCallUpdate::new(id.clone()).status(ToolStatus::InProgress);
            update.terminal_patch = Some(Box::new(TerminalPatch {
                retain_bytes,
                text: text[..length].to_owned(),
            }));
            self.save(ThreadEvent::ToolCallUpdate(update), events);
            text = &text[length..];
            retain_bytes += length;
            if text.is_empty() || self.capped() {
                break;
            }
        }
    }
}
