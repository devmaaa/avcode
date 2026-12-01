use serde::{Deserialize, Serialize};

use crate::{PlanEntry, ThreadEvent, ToolCall, ToolCallUpdate};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeTimelineGapReason {
    MissingTurnStart,
    DriverDisconnected,
    OutputLimit,
    #[serde(other)]
    Unknown,
}

/// Activity that can appear in a native subagent's timeline. The separate
/// tagged enum rules out nested wrappers and thread control events on disk.
/// It keeps its own unknown variant and uses the existing tool payloads.
/// Converting back to a thread event lets the app reuse its timeline reducer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NativeSubagentItem {
    MessageChunk {
        text: String,
    },
    ThoughtChunk {
        text: String,
    },
    ToolCall(ToolCall),
    ToolCallUpdate(ToolCallUpdate),
    Plan {
        entries: Vec<PlanEntry>,
    },
    #[serde(other)]
    Unknown,
}

impl NativeSubagentItem {
    /// Projects an activity event into a native timeline.
    pub fn from_event(event: ThreadEvent) -> Option<Self> {
        Some(match event {
            ThreadEvent::MessageChunk { text } => Self::MessageChunk { text },
            ThreadEvent::ThoughtChunk { text } => Self::ThoughtChunk { text },
            ThreadEvent::ToolCall(call) => Self::ToolCall(call),
            ThreadEvent::ToolCallUpdate(update) => Self::ToolCallUpdate(update),
            ThreadEvent::Plan { entries } => Self::Plan { entries },
            _ => return None,
        })
    }
}

impl From<NativeSubagentItem> for ThreadEvent {
    fn from(item: NativeSubagentItem) -> Self {
        match item {
            NativeSubagentItem::MessageChunk { text } => Self::MessageChunk { text },
            NativeSubagentItem::ThoughtChunk { text } => Self::ThoughtChunk { text },
            NativeSubagentItem::ToolCall(call) => Self::ToolCall(call),
            NativeSubagentItem::ToolCallUpdate(update) => Self::ToolCallUpdate(update),
            NativeSubagentItem::Plan { entries } => Self::Plan { entries },
            NativeSubagentItem::Unknown => Self::Unknown,
        }
    }
}
