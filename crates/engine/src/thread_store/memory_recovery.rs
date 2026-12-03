//! Retains only the in-memory facts needed if a thread task leaves a turn open.

use avcode_events::{StopReason, ThreadEvent};

use crate::thread_recovery::{interrupt_permission, interrupt_question, interrupted_end};
use crate::tool_settlement::OpenTools;

#[derive(Default)]
pub(super) struct MemoryRecovery {
    active: bool,
    decisions: Vec<ThreadEvent>,
    tools: OpenTools,
}

impl MemoryRecovery {
    pub(super) fn observe(&mut self, event: &ThreadEvent) {
        if event.opens_turn() || matches!(event, ThreadEvent::TurnEnd { .. }) {
            *self = Self {
                active: event.opens_turn(),
                ..Self::default()
            };
        }
        if self.active {
            self.tools.observe(event);
            match event {
                ThreadEvent::PermissionRequest { id, .. } => {
                    self.decisions.push(interrupt_permission(id.clone()));
                }
                ThreadEvent::QuestionRequested { id, .. } => {
                    self.decisions.push(interrupt_question(id.clone()));
                }
                ThreadEvent::PermissionResolved { id, .. } => {
                    self.decisions.retain(|event| !matches!(event, ThreadEvent::PermissionResolved { id: waiting, .. } if id == waiting));
                }
                ThreadEvent::QuestionResolved { id, .. } => {
                    self.decisions.retain(|event| !matches!(event, ThreadEvent::QuestionResolved { id: waiting, .. } if id == waiting));
                }
                _ => {}
            }
        }
    }

    pub(super) fn repair(&self) -> Vec<ThreadEvent> {
        if !self.active {
            return Vec::new();
        }
        self.decisions
            .iter()
            .cloned()
            .chain(self.tools.clone().settle(StopReason::Interrupted))
            .chain([interrupted_end()])
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use avcode_events::{Seq, ThreadLogEntry};

    use super::*;

    #[test]
    fn memory_repair_matches_the_last_open_turn() {
        let mut entries: Vec<_> = crate::stress_data::Session {
            len: 512,
            seed: crate::stress_data::SEED,
            tool_originals: false,
        }
        .entries()
        .take(111)
        .collect();
        entries.push(ThreadLogEntry {
            seq: Seq(112),
            time_ms: 112,
            event: ThreadEvent::EngineNotice {
                text: "Check pending work".into(),
            },
        });
        let mut recovery = MemoryRecovery::default();
        for entry in &entries {
            recovery.observe(&entry.event);
        }
        assert_eq!(
            recovery.repair(),
            crate::thread_recovery::close_interrupted(&entries)
        );
    }
}
