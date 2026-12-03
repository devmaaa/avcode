//! Driver output carried alongside a log event, with no sequence of its own.

use avcode_events::{NativeSubagentItem, Seq, ThreadEvent, ToolCallUpdate, ToolOutputRetention};
use avcode_storage::TerminalCheckpoint;

pub(crate) fn tool_update(event: &ThreadEvent) -> Option<(Option<&str>, &ToolCallUpdate)> {
    match event {
        ThreadEvent::ToolCallUpdate(update) => Some((None, update)),
        ThreadEvent::NativeSubagentEntry {
            id,
            item: NativeSubagentItem::ToolCallUpdate(update),
            ..
        } => Some((Some(id), update)),
        _ => None,
    }
}

pub(super) fn separate(event: &mut ThreadEvent, seq: Seq) -> (bool, Option<TerminalCheckpoint>) {
    let (native, update) = match event {
        ThreadEvent::ToolCallUpdate(update) => (None, update),
        ThreadEvent::NativeSubagentEntry {
            id,
            item: NativeSubagentItem::ToolCallUpdate(update),
            ..
        } => (Some(id.as_str()), update),
        _ => return (true, None),
    };
    let Some(retention) = update.retention.take() else {
        return (true, None);
    };
    let checkpoint = match retention {
        ToolOutputRetention::Terminal(content) => Some(TerminalCheckpoint {
            native: native.map(str::to_owned),
            tool: update.id.clone(),
            before_seq: seq,
            content,
        }),
        ToolOutputRetention::Edit(_) => None,
    };
    (
        *update != ToolCallUpdate::new(update.id.clone()),
        checkpoint,
    )
}
