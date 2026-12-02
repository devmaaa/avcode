//! Recoverable terminal output for tools that have exceeded their log budget.

use std::collections::HashSet;

use avcode_events::{
    NativeSubagentItem, Seq, ThreadEvent, ThreadId, ThreadLogEntry, ToolCallContent, ToolCallId,
};
use rusqlite::{Transaction, params};

use crate::error::{sqlite_integer, unsigned_integer};
use crate::{StorageError, Store};

#[derive(Clone, Debug)]
pub struct TerminalCheckpoint {
    pub native: Option<String>,
    pub tool: ToolCallId,
    /// The next log position when this checkpoint was saved.
    pub before_seq: Seq,
    pub content: Vec<ToolCallContent>,
}

// A Codex head and tail each hold at most 16 KiB. Allow for JSON escaping.
const MAX_ENCODED_BYTES: i64 = 256 * 1024;

impl Store {
    pub fn terminal_checkpoints(
        &self,
        thread: &ThreadId,
    ) -> Result<Vec<TerminalCheckpoint>, StorageError> {
        let mut statement = self.connection.prepare_cached(
            "SELECT scope, tool_id, content, before_seq FROM terminal_checkpoints
             WHERE thread_id = ?1 AND octet_length(content) <= ?2
             ORDER BY scope, tool_id",
        )?;
        let mut rows = statement.query(params![thread.as_str(), MAX_ENCODED_BYTES])?;
        let mut checkpoints = Vec::new();
        while let Some(row) = rows.next()? {
            let scope: String = row.get(0)?;
            let raw = row.get_ref(2)?.as_str().unwrap_or_default();
            if let Ok(content) = serde_json::from_str(raw) {
                checkpoints.push(TerminalCheckpoint {
                    native: (!scope.is_empty()).then_some(scope),
                    tool: ToolCallId::new(row.get::<_, String>(1)?),
                    before_seq: Seq(unsigned_integer(3, row.get(3)?)?),
                    content,
                });
            }
        }
        Ok(checkpoints)
    }
}

pub(crate) fn write_latest(
    connection: &rusqlite::Connection,
    checkpoints: &[(&ThreadId, &TerminalCheckpoint)],
) -> Result<(), StorageError> {
    let mut seen = HashSet::new();
    for &(thread, checkpoint) in checkpoints.iter().rev() {
        if seen.insert((thread, &checkpoint.native, &checkpoint.tool)) {
            write(connection, thread, checkpoint)?;
        }
    }
    Ok(())
}

fn write(
    connection: &rusqlite::Connection,
    thread: &ThreadId,
    checkpoint: &TerminalCheckpoint,
) -> Result<(), StorageError> {
    let content = serde_json::to_string(&checkpoint.content)?;
    connection.execute(
        "INSERT INTO terminal_checkpoints (thread_id, scope, tool_id, content, before_seq)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (thread_id, scope, tool_id) DO UPDATE
             SET content = excluded.content, before_seq = excluded.before_seq
         WHERE content != excluded.content OR before_seq != excluded.before_seq",
        params![
            thread.as_str(),
            checkpoint.native.as_deref().unwrap_or(""),
            checkpoint.tool.0,
            content,
            sqlite_integer("seq", checkpoint.before_seq.0)?,
        ],
    )?;
    Ok(())
}

pub(crate) fn remove_superseded(
    transaction: &Transaction<'_>,
    thread: &ThreadId,
    entry: &ThreadLogEntry,
) -> Result<(), StorageError> {
    let (scope, tool, superseded) = match &entry.event {
        ThreadEvent::ToolCall(call) => ("", &call.id, true),
        ThreadEvent::ToolCallUpdate(update) => (
            "",
            &update.id,
            update.status.is_some_and(|status| status.is_finished()),
        ),
        ThreadEvent::NativeSubagentEntry { id, item, .. } => match item {
            NativeSubagentItem::ToolCall(call) => (id.as_str(), &call.id, true),
            NativeSubagentItem::ToolCallUpdate(update) => (
                id.as_str(),
                &update.id,
                update.status.is_some_and(|status| status.is_finished()),
            ),
            _ => return Ok(()),
        },
        _ => return Ok(()),
    };
    if superseded {
        transaction
            .prepare_cached(
                "DELETE FROM terminal_checkpoints
             WHERE thread_id = ?1 AND scope = ?2 AND tool_id = ?3 AND before_seq <= ?4",
            )?
            .execute(params![
                thread.as_str(),
                scope,
                tool.0,
                sqlite_integer("seq", entry.seq.0)?
            ])?;
    }
    Ok(())
}
