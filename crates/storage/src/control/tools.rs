//! Unfinished root and native tools with their restart ordering facts.

use avcode_events::{
    NativeSubagentItem, Seq, ThreadEvent, ThreadId, ThreadLogEntry, ToolCall, ToolCallId,
    ToolCallUpdate, ToolStatus,
};
use rusqlite::{Connection, params};

use crate::error::{sqlite_integer, unsigned_integer};
use crate::{StorageError, Store};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenTool {
    pub native: Option<String>,
    pub id: ToolCallId,
    pub status: ToolStatus,
    pub first: Seq,
    pub turn_order: Option<Seq>,
    pub background_order: Option<Seq>,
    pub restarted_in_turn: bool,
}

pub fn open_tool_order(tool: &OpenTool, live: bool) -> (u8, Seq, Option<&str>, &str) {
    let (group, seq) = match (
        tool.native.is_some(),
        tool.turn_order,
        tool.background_order,
    ) {
        (false, _, Some(background)) if !live || !tool.restarted_in_turn => (0, background),
        (false, at, _) => (1, at.unwrap_or(tool.first)),
        (true, Some(at), _) if live => (1, at),
        (true, _, _) => (2, tool.first),
    };
    (group, seq, tool.native.as_deref(), &tool.id.0)
}

pub(super) struct ToolTransition<'a> {
    pub native: Option<&'a str>,
    pub id: &'a ToolCallId,
    pub status: ToolStatus,
    pub announced: bool,
}

fn call<'a>(native: Option<&'a str>, call: &'a ToolCall) -> ToolTransition<'a> {
    ToolTransition {
        native,
        id: &call.id,
        status: call.status,
        announced: true,
    }
}

fn update<'a>(native: Option<&'a str>, update: &'a ToolCallUpdate) -> Option<ToolTransition<'a>> {
    Some(ToolTransition {
        native,
        id: &update.id,
        status: update.status?,
        announced: false,
    })
}

pub(super) fn transition(event: &ThreadEvent) -> Option<ToolTransition<'_>> {
    match event {
        ThreadEvent::ToolCall(tool) => Some(call(None, tool)),
        ThreadEvent::ToolCallUpdate(tool) => update(None, tool),
        ThreadEvent::NativeSubagentEntry { id, item, .. } => match item {
            NativeSubagentItem::ToolCall(tool) => Some(call(Some(id), tool)),
            NativeSubagentItem::ToolCallUpdate(tool) => update(Some(id), tool),
            _ => None,
        },
        _ => None,
    }
}

impl Store {
    pub fn open_tools(&self, thread: &ThreadId) -> Result<Vec<OpenTool>, StorageError> {
        let mut query = self.connection.prepare_cached(
            "SELECT native, scope, tool_id, status, first_seq, turn_order, background_order, restarted_in_turn
             FROM open_tools WHERE thread_id = ?1 AND is_open",
        )?;
        let mut rows = query.query([thread.as_str()])?;
        let mut tools = Vec::new();
        while let Some(row) = rows.next()? {
            let scope = row.get::<_, bool>(0)?.then(|| row.get(1)).transpose()?;
            let order = |index| {
                row.get::<_, Option<i64>>(index)?
                    .map(|seq| unsigned_integer(index, seq).map(Seq))
                    .transpose()
            };
            tools.push(OpenTool {
                native: scope,
                id: ToolCallId::new(row.get::<_, String>(2)?),
                status: serde_json::from_str(
                    row.get_ref(3)?.as_str().map_err(rusqlite::Error::from)?,
                )?,
                first: Seq(unsigned_integer(4, row.get(4)?)?),
                turn_order: order(5)?,
                background_order: order(6)?,
                restarted_in_turn: row.get(7)?,
            });
        }
        Ok(tools)
    }
}

pub(super) fn observe(
    connection: &Connection,
    thread: &str,
    turn: Option<Seq>,
    entry: &ThreadLogEntry,
) -> Result<(), StorageError> {
    if entry.event.opens_turn() || matches!(entry.event, ThreadEvent::TurnEnd { .. }) {
        connection.prepare_cached(
            "DELETE FROM open_tools WHERE thread_id = ?1 AND native = 0 AND background_order IS NULL",
        )?.execute([thread])?;
        connection.prepare_cached(
            "UPDATE open_tools SET turn_order = NULL, restarted_in_turn = 0 WHERE thread_id = ?1 AND turn_order IS NOT NULL",
        )?.execute([thread])?;
    }
    let Some(tool) = transition(&entry.event) else {
        return Ok(());
    };
    let scope = tool.native.unwrap_or_default();
    let native = tool.native.is_some();
    if tool.status.is_finished() && (native || turn.is_none()) {
        connection.prepare_cached(
            "DELETE FROM open_tools WHERE thread_id = ?1 AND native = ?2 AND scope = ?3 AND tool_id = ?4",
        )?.execute(params![thread, native, scope, tool.id.0])?;
        return Ok(());
    }
    let seq = sqlite_integer("seq", entry.seq.0)?;
    let status = serde_json::to_string(&tool.status)?;
    let open = !tool.status.is_finished();
    let background = (!native && tool.status == ToolStatus::Background).then_some(seq);
    // During a turn a finished root ID still tells us whether a later
    // background update would have interrupted the old restart seed.
    connection.prepare_cached(
        "INSERT INTO open_tools VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT DO UPDATE SET
             first_seq = CASE WHEN (?11 AND NOT excluded.native) OR NOT is_open
                              THEN excluded.first_seq ELSE first_seq END,
             turn_order = CASE WHEN ?11 OR NOT is_open OR NOT excluded.is_open
                               THEN excluded.turn_order ELSE coalesce(turn_order, excluded.turn_order) END,
             background_order = CASE WHEN excluded.is_open
                                     THEN coalesce(background_order, excluded.background_order) END,
             restarted_in_turn = restarted_in_turn OR excluded.restarted_in_turn,
             is_open = excluded.is_open,
             status = excluded.status",
    )?.execute(params![thread, native, scope, tool.id.0, seq, (open && turn.is_some()).then_some(seq),
        background, (tool.announced || !open) && turn.is_some(), open, status, tool.announced])?;
    Ok(())
}
