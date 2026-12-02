//! Indexed facts saved with the log body for turn boundaries and tool titles.

use avcode_events::{NativeSubagentItem, ThreadEvent, ToolCallId, ToolKind};
use rusqlite::{Connection, OptionalExtension, params};

use crate::projection::ToolInThread;

pub(crate) const ORDINARY: i64 = 0;
pub(crate) const TURN_START: i64 = 1;
pub(crate) const LEGACY_TOOL: i64 = 2;
pub(crate) const TURN_END: i64 = 3;
// Older SQL admitted the opening's body by type even if its text was invalid.
pub(crate) const INVALID_OPENING: i64 = 4;

pub(crate) fn read_class(event: &ThreadEvent) -> i64 {
    match event {
        event if event.opens_turn() => TURN_START,
        ThreadEvent::TurnEnd { .. } => TURN_END,
        ThreadEvent::ToolCall(_)
        | ThreadEvent::ToolCallUpdate(_)
        | ThreadEvent::NativeSubagentEntry { .. } => LEGACY_TOOL,
        _ => ORDINARY,
    }
}

pub(crate) fn store_title(
    connection: &Connection,
    thread: &str,
    seq: i64,
    event: &ThreadEvent,
) -> rusqlite::Result<()> {
    let Some((scope, id, title, terminal)) = title_fact(event) else {
        return Ok(());
    };
    connection
        .prepare_cached(
            "INSERT INTO thread_tool_titles (thread_id, seq, scope, tool_id, title, terminal)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?
        .execute(params![thread, seq, scope, id.0, title, terminal])?;
    Ok(())
}

fn title_fact(event: &ThreadEvent) -> Option<(Option<&str>, &ToolCallId, &str, bool)> {
    match event {
        ThreadEvent::ToolCall(call) => {
            Some((None, &call.id, &call.title, call.kind == ToolKind::Execute))
        }
        ThreadEvent::ToolCallUpdate(update) => Some((
            None,
            &update.id,
            update.title.as_deref()?,
            update.kind == Some(ToolKind::Execute),
        )),
        ThreadEvent::NativeSubagentEntry { id, item, .. } => match item {
            NativeSubagentItem::ToolCall(call) => Some((Some(id), &call.id, &call.title, false)),
            NativeSubagentItem::ToolCallUpdate(update) => {
                Some((Some(id), &update.id, update.title.as_deref()?, false))
            }
            _ => None,
        },
        _ => None,
    }
}

pub(crate) fn tool_title(
    connection: &Connection,
    thread: &str,
    (scope, tool): ToolInThread<'_>,
    start: i64,
    before: i64,
    active_step: bool,
) -> rusqlite::Result<Option<String>> {
    connection
        .prepare_cached(
            "SELECT CASE WHEN ?6 AND terminal THEN 'Run command' ELSE title END
             FROM thread_tool_titles
             WHERE thread_id = ?1 AND seq > ?2 AND tool_id = ?3 AND scope IS ?4 AND seq < ?5
             ORDER BY seq DESC LIMIT 1",
        )?
        .query_row(
            params![thread, start, tool.0, scope, before, active_step],
            |row| row.get(0),
        )
        .optional()
}
