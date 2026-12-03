//! Tracks tool starts and settlements that affect a child thread's summary.

use avcode_events::{ThreadEvent, ToolCallId, ToolKind, ToolStatus};
use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation as _;

const MAX_STEP_CHARS: usize = 80;
const MAX_ACTIVE_TOOLS: usize = 64;
const MAX_BACKGROUND_COMMANDS: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ActiveTool {
    pub(crate) id: ToolCallId,
    pub(crate) title: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) background: bool,
}

struct Transition<'a> {
    id: &'a ToolCallId,
    status: ToolStatus,
    title: Option<&'a str>,
}

fn transition(event: &ThreadEvent) -> Option<Transition<'_>> {
    Some(match event {
        ThreadEvent::ToolCall(call) => Transition {
            id: &call.id,
            status: call.status,
            title: filtered_title(Some(call.kind), Some(&call.title)),
        },
        ThreadEvent::ToolCallUpdate(update) => Transition {
            id: &update.id,
            status: update.status?,
            title: filtered_title(update.kind, update.title.as_deref()),
        },
        _ => return None,
    })
}

fn filtered_title(kind: Option<ToolKind>, title: Option<&str>) -> Option<&str> {
    if kind == Some(ToolKind::Execute) {
        Some("Run command")
    } else {
        title
    }
}

pub(crate) fn changes_status(event: &ThreadEvent) -> bool {
    transition(event).is_some_and(|tool| {
        matches!(tool.status, ToolStatus::InProgress | ToolStatus::Background)
            || tool.status.is_finished()
    })
}

pub(crate) fn starting_without_title<'a>(
    tools: &[ActiveTool],
    event: &'a ThreadEvent,
) -> Option<&'a ToolCallId> {
    let tool = transition(event)?;
    (tool.status == ToolStatus::InProgress
        && tool.title.is_none()
        && tools.iter().all(|active| active.id != *tool.id))
    .then_some(tool.id)
}

pub(crate) fn advance(
    tools: &mut Vec<ActiveTool>,
    event: &ThreadEvent,
    previous: Option<&str>,
    live_step: bool,
) -> bool {
    let Some(tool) = transition(event) else {
        return false;
    };
    let index = tools.iter().position(|active| active.id == *tool.id);
    match (tool.status, index) {
        (ToolStatus::Background, Some(index)) if !tools[index].background => {
            tools[index].background = true;
        }
        (status, None)
            if status == ToolStatus::Background
                || (status == ToolStatus::InProgress && live_step) =>
        {
            let background = status == ToolStatus::Background;
            if background {
                if tools.iter().filter(|tool| tool.background).count() == MAX_BACKGROUND_COMMANDS {
                    return false;
                }
            } else if tools.iter().filter(|tool| !tool.background).count() == MAX_ACTIVE_TOOLS
                && let Some(index) = tools.iter().position(|tool| !tool.background)
            {
                tools.remove(index);
            }
            tools.push(ActiveTool {
                id: tool.id.clone(),
                title: tool.title.or(previous).and_then(one_line),
                background,
            });
        }
        (status, Some(index)) if status.is_finished() => {
            tools.remove(index);
        }
        _ => return false,
    }
    true
}

fn one_line(title: &str) -> Option<String> {
    let title = title
        .split(['\r', '\n', '\u{85}', '\u{2028}', '\u{2029}'])
        .next()?
        .trim();
    if title.is_empty() || title.contains(['=', '$']) || title.chars().any(char::is_control) {
        return None;
    }
    if title.chars().take(MAX_STEP_CHARS + 1).count() <= MAX_STEP_CHARS {
        return Some(title.to_owned());
    }
    let mut remaining = MAX_STEP_CHARS - 1;
    let mut end = 0;
    for cluster in title.graphemes(true) {
        let Some(left) = remaining.checked_sub(cluster.chars().count()) else {
            break;
        };
        remaining = left;
        end += cluster.len();
    }
    Some(format!("{}…", &title[..end]))
}
