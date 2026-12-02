//! Saves open tool output at turn boundaries.

use avcode_events::{ThreadEvent, ToolCallId, ToolCallUpdate, ToolStatus};

use super::{Tools, Translation};

impl Tools {
    pub(in crate::codex::translate) fn finish(&mut self, status: ToolStatus) -> Translation {
        self.finish_tools(status, &[], true)
    }

    pub(in crate::codex::translate) fn finish_output(
        &mut self,
        status: ToolStatus,
        background: &[ToolCallId],
    ) -> Translation {
        self.finish_tools(status, background, false)
    }

    fn finish_tools(
        &mut self,
        status: ToolStatus,
        background: &[ToolCallId],
        all: bool,
    ) -> Translation {
        let mut active: Vec<_> = self
            .active
            .iter()
            .map(|(id, order)| (id.clone(), *order))
            .collect();
        active.sort_unstable_by_key(|(_, order)| *order);
        let events = active
            .into_iter()
            .filter_map(|(id, _)| {
                let retained = self.retained_command(&id);
                if background.contains(&id) {
                    return retained.map(|content| {
                        ThreadEvent::ToolCallUpdate(ToolCallUpdate::new(id).content(content))
                    });
                }
                let pending = self
                    .edit_progress
                    .remove(&id)
                    .and_then(|mut edit| edit.take());
                let plan = self.plans.remove(&id).and_then(|plan| plan.retained());
                if !all && pending.is_none() && retained.is_none() && plan.is_none() {
                    return None;
                }
                self.active.remove(&id);
                self.commands.remove(&id);
                self.settled.insert(id.clone());
                let mut update = pending.unwrap_or_else(|| ToolCallUpdate::new(id));
                update.status = Some(status);
                update.content = update.content.or(retained).or(plan);
                Some(ThreadEvent::ToolCallUpdate(update))
            })
            .collect();
        Translation {
            events,
            ..Translation::default()
        }
    }
}
