//! Bounds incremental proposed-plan drafts and preserves their retained text.

use avcode_events::{ThreadEvent, ToolCallContent, ToolCallId};

use crate::driver::tool_output::ProgressBudget;

const PART: usize = 16 * 1024;

#[derive(Default)]
pub(super) struct PlanOutput {
    budget: ProgressBudget,
    head: String,
    tail: String,
    total: usize,
}

impl PlanOutput {
    pub(super) fn save(&mut self, id: ToolCallId, text: &str, events: &mut Vec<ThreadEvent>) {
        let length = if self.total == self.head.len() {
            text.floor_char_boundary(text.len().min(PART - self.head.len()))
        } else {
            0
        };
        self.head.push_str(&text[..length]);
        self.tail.push_str(&text[length..]);
        let discard = self
            .tail
            .ceil_char_boundary(self.tail.len().saturating_sub(PART));
        self.tail.drain(..discard);
        self.total = self.total.saturating_add(text.len());
        if !self.budget.capped() {
            self.budget.save(
                ThreadEvent::ProposedPlanChunk {
                    id,
                    text: text.into(),
                },
                events,
            );
        }
    }

    pub(super) fn retained(self) -> Option<Vec<ToolCallContent>> {
        if !self.budget.capped() {
            return None;
        }
        let omitted = self.total - self.head.len() - self.tail.len();
        let mut text = self.head;
        if omitted > 0 {
            text.push_str(&format!(
                "\n\n[avcode omitted {omitted} bytes of the proposed plan]\n\n"
            ));
        }
        text.push_str(&self.tail);
        Some(vec![ToolCallContent::Text { text }])
    }
}
