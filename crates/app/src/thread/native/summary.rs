//! Status, bounded live excerpts and settled counts for native subagent cards.

use std::collections::HashSet;

use avcode_events::{SubagentStatus, ToolCallContent, ToolKind, ToolStatus};

use super::{Item, NativeSubagent};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Working,
    Waiting,
    Done,
    Failed,
    Stopped,
    Interrupted,
    Partial,
    Idle,
}

impl State {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Working => "Working",
            Self::Waiting => "Waiting for you",
            Self::Done => "Done",
            Self::Failed => "Failed",
            Self::Stopped => "Stopped",
            Self::Interrupted => "Interrupted",
            Self::Partial => "Partial",
            Self::Idle => "Idle",
        }
    }

    pub(crate) fn visible(self) -> bool {
        matches!(
            self,
            Self::Working | Self::Waiting | Self::Failed | Self::Partial
        )
    }

    pub(crate) fn ongoing(self) -> bool {
        matches!(self, Self::Working | Self::Waiting | Self::Partial)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Totals {
    tools: usize,
    files: usize,
}

impl Totals {
    pub(super) fn from_items(items: &[Item]) -> Self {
        let mut tools = 0;
        let mut files = HashSet::new();
        for item in items {
            let Item::Tool(call) = item else { continue };
            tools += usize::from(matches!(
                call.status,
                ToolStatus::InProgress | ToolStatus::Completed | ToolStatus::Failed
            ));
            if call.status == ToolStatus::Completed
                && matches!(
                    call.kind,
                    ToolKind::Edit | ToolKind::Delete | ToolKind::Move
                )
            {
                files.extend(call.locations.iter().map(|location| location.path.as_str()));
            }
            files.extend(call.content.iter().filter_map(|content| match content {
                ToolCallContent::Diff(diff) => Some(diff.path.as_str()),
                ToolCallContent::BinaryDiff { path, .. } => Some(path.as_str()),
                _ => None,
            }));
        }
        Self {
            tools,
            files: files.len(),
        }
    }

    fn line(&self) -> String {
        let tool = if self.tools == 1 { "tool" } else { "tools" };
        let file = if self.files == 1 { "file" } else { "files" };
        format!("{} {tool} · {} {file} changed", self.tools, self.files)
    }
}

impl NativeSubagent {
    pub(crate) fn state(&self) -> State {
        if let Some(state) = self.ended_with_turn {
            return state;
        }
        if self.timeline.pending_decision_count() > 0 {
            return State::Waiting;
        }
        match self.status {
            SubagentStatus::Started | SubagentStatus::Running => State::Working,
            SubagentStatus::RequiresAction => State::Waiting,
            SubagentStatus::Completed => State::Done,
            SubagentStatus::Failed => State::Failed,
            SubagentStatus::Cancelled => State::Stopped,
            SubagentStatus::Idle => State::Idle,
            SubagentStatus::Unknown => State::Partial,
        }
    }

    pub(crate) fn gap_description(&self) -> Option<&'static str> {
        use avcode_events::NativeTimelineGapReason::*;
        Some(match self.gap? {
            MissingTurnStart => {
                "Part of this subagent’s activity is missing because the harness did not identify its turn."
            }
            MissingTaskHistory => {
                "Part of this subagent’s activity is missing because avcode could not restore its earlier task."
            }
            DriverDisconnected => {
                "Part of this subagent’s activity is missing because the harness disconnected."
            }
            OutputLimit => {
                "Part of this subagent’s activity is missing because the output limit was reached."
            }
            Unknown => "Part of this subagent’s activity is missing.",
        })
    }

    pub(crate) fn description(&self) -> String {
        if let Some(totals) = &self.totals {
            return self.timeline.timeline.elapsed.map_or_else(
                || totals.line(),
                |elapsed| {
                    format!(
                        "{} · {}",
                        totals.line(),
                        crate::conversation::turn::elapsed_label(elapsed)
                    )
                },
            );
        }
        self.open_calls
            .last()
            .and_then(|&(_, index)| match self.timeline.items().get(index)? {
                Item::Tool(call) => Some(call.title.as_str()),
                _ => None,
            })
            .or_else(|| self.timeline.active_step())
            .map(str::to_owned)
            .or_else(|| match self.timeline.items().get(self.latest_text?)? {
                Item::Message { text } | Item::Thought { text } => Some(tail(text)),
                _ => None,
            })
            .filter(|line| !line.is_empty())
            .unwrap_or_else(|| {
                if self.partial() {
                    "Timeline is incomplete"
                } else {
                    "Following activity"
                }
                .into()
            })
    }
}

fn tail(text: &str) -> String {
    let mut chars = text.chars().rev().take(120).collect::<Vec<_>>();
    chars.reverse();
    let text = chars.into_iter().collect::<String>();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn finished(status: SubagentStatus) -> bool {
    matches!(
        status,
        SubagentStatus::Completed | SubagentStatus::Failed | SubagentStatus::Cancelled
    )
}
