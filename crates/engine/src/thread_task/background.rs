//! Tracks work the driver reported may continue after its turn.

use std::collections::HashSet;

use avcode_events::{NativeTimelineGapReason, SubagentStatus, ThreadEvent, ToolCallId};

const MAX_TRACKED: usize = 256;
const MAX_ID_BYTES: usize = 4096;

#[derive(Default)]
pub(crate) struct BackgroundWork {
    native: HashSet<String>,
    tools: HashSet<ToolCallId>,
    untracked: bool,
}

impl BackgroundWork {
    pub(crate) fn is_known(&self) -> bool {
        self.untracked || !self.native.is_empty() || !self.tools.is_empty()
    }

    pub(crate) fn keep_tools(&mut self, ids: Vec<ToolCallId>) {
        for id in ids {
            if self.tools.len() < MAX_TRACKED && id.0.len() <= MAX_ID_BYTES {
                self.tools.insert(id);
            } else if !self.tools.contains(&id) {
                self.untracked = true;
            }
        }
    }

    pub(crate) fn keep_natives(&mut self, ids: &[String]) {
        for id in ids {
            self.keep_native(id);
        }
    }

    fn keep_native(&mut self, id: &str) {
        if self.native.len() < MAX_TRACKED && id.len() <= MAX_ID_BYTES {
            self.native.insert(id.to_owned());
        } else if !self.native.contains(id) {
            self.untracked = true;
        }
    }

    pub(crate) fn observe(&mut self, event: &ThreadEvent) {
        match event {
            ThreadEvent::Subagent {
                id,
                status:
                    SubagentStatus::Started | SubagentStatus::Running | SubagentStatus::RequiresAction,
                ..
            } => self.keep_native(id),
            ThreadEvent::Subagent { id, status, .. } if *status != SubagentStatus::Unknown => {
                self.native.remove(id);
            }
            ThreadEvent::NativeTimelineGap {
                id,
                reason: NativeTimelineGapReason::DriverDisconnected,
            } => {
                self.native.remove(id);
            }
            ThreadEvent::ToolCall(call) if call.status.is_finished() => {
                self.tools.remove(&call.id);
            }
            ThreadEvent::ToolCallUpdate(update)
                if update.status.is_some_and(|status| status.is_finished()) =>
            {
                self.tools.remove(&update.id);
            }
            ThreadEvent::HarnessSessionReset => *self = Self::default(),
            _ => {}
        }
    }
}
