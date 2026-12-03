//! Read legacy native tool identities and statuses without retaining their output.

use std::io::BufReader;

use avcode_events::{
    NativeSubagentItem, Seq, ThreadEvent, ToolCall, ToolCallId, ToolCallUpdate, ToolKind,
    ToolStatus,
};
use rusqlite::{Connection, MAIN_DB, params};
use serde::Deserialize;

use crate::StorageError;

#[derive(Deserialize)]
struct Event {
    #[serde(rename = "type")]
    kind: EventKind,
    id: Option<String>,
    item: Option<Item>,
    owning_turn_start: Option<Seq>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum EventKind {
    NativeSubagentEntry,
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Item {
    #[serde(rename = "type")]
    kind: ItemKind,
    id: Option<String>,
    status: Option<ToolStatus>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ItemKind {
    ToolCall,
    ToolCallUpdate,
    #[serde(other)]
    Other,
}

pub(super) fn observe(
    connection: &Connection,
    thread: &str,
    seq: i64,
    rowid: i64,
) -> Result<(), StorageError> {
    let Some(Event {
        kind: EventKind::NativeSubagentEntry,
        id: Some(scope),
        item: Some(item),
        ..
    }) = read(connection, rowid)?
    else {
        return Ok(());
    };
    connection
        .prepare_cached("INSERT INTO oversized_native_entries VALUES (?1, ?2)")?
        .execute(params![thread, seq])?;
    let status = match item.kind {
        ItemKind::ToolCall => Some(item.status.unwrap_or_default()),
        ItemKind::ToolCallUpdate => item.status,
        ItemKind::Other => None,
    };
    if let (Some(tool), Some(status)) = (item.id, status) {
        super::update(
            connection,
            thread,
            (&scope, super::TOOL, &tool),
            seq,
            !status.is_finished(),
        )?;
    }
    Ok(())
}

fn read(connection: &Connection, rowid: i64) -> Result<Option<Event>, StorageError> {
    let blob = connection.blob_open(MAIN_DB, "thread_log", "event_json", rowid, true)?;
    // Skip the bodies of unknown fields instead of materializing a large output.
    match serde_json::from_reader(BufReader::new(blob)) {
        Ok(event) => Ok(Some(event)),
        Err(error) if error.is_io() => Err(error.into()),
        Err(_) => Ok(None),
    }
}

pub(crate) fn read_oversized_native(
    connection: &Connection,
    rowid: i64,
) -> Result<Option<ThreadEvent>, StorageError> {
    let Some(Event {
        kind: EventKind::NativeSubagentEntry,
        id: Some(id),
        item: Some(item),
        owning_turn_start,
    }) = read(connection, rowid)?
    else {
        return Ok(None);
    };
    let item = match (item.kind, item.id, item.status) {
        (ItemKind::ToolCall, Some(id), status) => {
            let mut call = ToolCall::new(ToolCallId::new(id), "", ToolKind::Other);
            call.status = status.unwrap_or_default();
            NativeSubagentItem::ToolCall(call)
        }
        (ItemKind::ToolCallUpdate, Some(id), Some(status)) => NativeSubagentItem::ToolCallUpdate(
            ToolCallUpdate::new(ToolCallId::new(id)).status(status),
        ),
        _ => NativeSubagentItem::Unknown,
    };
    Ok(Some(ThreadEvent::NativeSubagentEntry {
        id,
        item,
        owning_turn_start,
    }))
}
