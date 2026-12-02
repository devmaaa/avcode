//! Native timeline facts needed to settle interrupted work without replaying on startup.

use avcode_events::{
    NativeSubagentItem, NativeTimelineGapReason, SubagentStatus, ThreadEvent, ThreadId,
    ThreadLogEntry, ToolCallId,
};
use rusqlite::{Connection, params};

use crate::error::sqlite_integer;
use crate::frame::Decoder;
use crate::{StorageError, Store};

mod oversized;
pub(crate) use oversized::read_oversized_native;

#[derive(Debug, Default)]
pub struct NativeRestartWork {
    pub scopes: Vec<String>,
    pub tools: Vec<(String, ToolCallId)>,
}

const SCOPE: i64 = 0;
const TOOL: i64 = 1;

impl Store {
    pub fn native_restart_work(
        &self,
        thread: &ThreadId,
    ) -> Result<NativeRestartWork, StorageError> {
        let mut statement = self.connection.prepare_cached(
            "SELECT scope, kind, tool_id FROM native_restart_work WHERE thread_id = ?1
             ORDER BY first_seq, scope, kind, tool_id",
        )?;
        let mut rows = statement.query([thread.as_str()])?;
        let mut work = NativeRestartWork::default();
        while let Some(row) = rows.next()? {
            let scope: String = row.get(0)?;
            if row.get::<_, i64>(1)? == SCOPE {
                work.scopes.push(scope);
            } else {
                work.tools
                    .push((scope, ToolCallId::new(row.get::<_, String>(2)?)));
            }
        }
        Ok(work)
    }

    /// Commits the restart settlements and discards the examined checkpoints
    /// together. A future root activity value retains its root checkpoints.
    pub fn commit_restart_repair(
        &mut self,
        entries: &[(&ThreadId, &ThreadLogEntry)],
        examined: &[(ThreadId, bool)],
    ) -> Result<(), StorageError> {
        let has_checkpoints = self
            .connection
            .prepare("SELECT 1 FROM terminal_checkpoints LIMIT 1")?
            .exists([])?;
        if entries.is_empty() && !has_checkpoints {
            return Ok(());
        }
        let transaction = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        crate::thread_log::append_entries(&transaction, entries)?;
        if has_checkpoints {
            let mut clear = transaction.prepare(
                "DELETE FROM terminal_checkpoints WHERE thread_id = ?1 AND (?2 OR scope != '')",
            )?;
            for (thread, include_root) in examined {
                clear.execute(params![thread.as_str(), include_root])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }
}

pub(crate) fn observe(
    connection: &Connection,
    thread: &str,
    entry: &ThreadLogEntry,
) -> Result<(), StorageError> {
    let seq = || sqlite_integer("seq", entry.seq.0);
    match &entry.event {
        ThreadEvent::Subagent { id, status, .. } if *status != SubagentStatus::Unknown => {
            let active = matches!(
                status,
                SubagentStatus::Started | SubagentStatus::Running | SubagentStatus::RequiresAction
            );
            update(connection, thread, (id, SCOPE, ""), seq()?, active)?;
        }
        ThreadEvent::NativeWorkContinues { ids } => {
            let seq = seq()?;
            for id in ids {
                update(connection, thread, (id, SCOPE, ""), seq, true)?;
            }
        }
        ThreadEvent::NativeTimelineGap {
            id,
            reason: NativeTimelineGapReason::DriverDisconnected,
        } => {
            update(connection, thread, (id, SCOPE, ""), seq()?, false)?;
        }
        ThreadEvent::NativeSubagentEntry { id, item, .. } => {
            let tool = match item {
                NativeSubagentItem::ToolCall(call) => Some((&call.id, call.status)),
                NativeSubagentItem::ToolCallUpdate(update) => {
                    update.status.map(|status| (&update.id, status))
                }
                _ => None,
            };
            if let Some((tool, status)) = tool {
                update(
                    connection,
                    thread,
                    (id, TOOL, &tool.0),
                    seq()?,
                    !status.is_finished(),
                )?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn update(
    connection: &Connection,
    thread: &str,
    (scope, kind, tool): (&str, i64, &str),
    seq: i64,
    open: bool,
) -> rusqlite::Result<()> {
    if open {
        connection
            .prepare_cached(
                "INSERT OR IGNORE INTO native_restart_work VALUES (?1, ?2, ?3, ?4, ?5)",
            )?
            .execute(params![thread, scope, kind, tool, seq])?;
    } else {
        connection.prepare_cached(
            "DELETE FROM native_restart_work WHERE thread_id = ?1 AND scope = ?2 AND kind = ?3 AND tool_id = ?4",
        )?.execute(params![thread, scope, kind, tool])?;
    }
    Ok(())
}

/// Seed the projection from older native logs. If it already exists, revisit
/// only threads with legacy rows the first backfill could have skipped.
pub(crate) fn backfill(connection: &Connection, seed: bool) -> Result<(), StorageError> {
    let mut candidates = connection.prepare(
        "SELECT id FROM threads WHERE
         EXISTS (SELECT 1 FROM thread_log WHERE thread_id = threads.id
                 AND codec = 0 AND read_class IN (0, 2) AND octet_length(event_json) > ?2)
         OR (?1 AND (
             CASE WHEN json_valid(driver_json)
                  THEN json_extract(driver_json, '$.driver') IN ('claude', 'antigravity')
                  ELSE 0 END
             OR EXISTS (SELECT 1 FROM thread_tool_titles WHERE thread_id = threads.id AND scope IS NOT NULL)
             OR EXISTS (SELECT 1 FROM terminal_checkpoints WHERE thread_id = threads.id AND scope != '')
         ))",
    )?;
    let mut logs = connection.prepare(
        "SELECT seq, time_ms,
             CASE WHEN octet_length(event_json) <= ?2 THEN event_json END,
             codec, decoded_bytes, read_class,
             CASE WHEN codec = 0 AND octet_length(event_json) > ?2 THEN rowid END
         FROM thread_log WHERE thread_id = ?1 AND read_class IN (0, 2)
         ORDER BY seq",
    )?;
    let mut decoder = Decoder::default();
    let limit = crate::tool_payload::REVIEW_BYTES;
    let mut threads = candidates.query(params![seed, limit])?;
    let mut clear = connection.prepare("DELETE FROM native_restart_work WHERE thread_id = ?1")?;
    while let Some(thread) = threads.next()? {
        let thread: String = thread.get(0)?;
        clear.execute([&thread])?;
        let mut rows = logs.query(params![thread, limit])?;
        while let Some(row) = rows.next()? {
            if let Some(rowid) = row.get(6)? {
                oversized::observe(connection, &thread, row.get(0)?, rowid)?;
            } else {
                let entry = crate::thread_log::decode_entry(row, &mut decoder, limit as usize)?;
                observe(connection, &thread, &entry)?;
            }
        }
    }
    Ok(())
}
