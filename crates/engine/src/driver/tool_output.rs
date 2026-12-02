//! Limits durable progress for a tool independently of its provider's final result.

use avcode_events::{TerminalPatch, ThreadEvent, ToolCallId, ToolCallUpdate, ToolStatus};

use crate::event_delivery::serialized_size;

const PROGRESS_BYTES: usize = 512 * 1024;
pub(crate) const PATCH_BYTES: usize = 8 * 1024;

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
                text: "avcode reached the live output limit for a tool. The retained output and omitted byte count will appear when the tool ends.".into(),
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
