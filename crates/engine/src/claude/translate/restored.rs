//! Rebuilds the task links avcode saved for a resumed harness session.

use avcode_events::{SubagentStatus, ThreadEvent, ThreadLogEntry};

use super::{History, Subagents};

impl History {
    pub(in crate::claude) fn restore_tasks(&mut self, entries: Vec<ThreadLogEntry>, session: &str) {
        let mut restored = Subagents::default();
        for entry in entries {
            match entry.event {
                ThreadEvent::HarnessSessionReset | ThreadEvent::HarnessConversationCleared => {
                    restored = Subagents::default();
                }
                ThreadEvent::Subagent {
                    id,
                    status,
                    title,
                    parent,
                    ..
                } => {
                    restored.restore_agent(&id, status, title, parent);
                }
                ThreadEvent::NativeSubagentLinked {
                    id,
                    harness_session,
                    task,
                } if harness_session == session => {
                    if !restored.announced(&id) {
                        restored.restore_agent(&id, SubagentStatus::Idle, None, None);
                    }
                    restored.bind_task(&task, &id);
                }
                _ => {}
            }
        }
        restored.retain_saved_links();
        self.subagents = restored;
    }
}
