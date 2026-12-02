//! Read legacy native tool identities and statuses without retaining their output.

use std::io::BufReader;

use avcode_events::ToolStatus;
use rusqlite::{Connection, MAIN_DB, params};
use serde::Deserialize;

use crate::StorageError;

#[derive(Deserialize)]
struct Event {
    #[serde(rename = "type")]
    kind: EventKind,
    id: Option<String>,
    item: Option<Item>,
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
    let blob = connection.blob_open(MAIN_DB, "thread_log", "event_json", rowid, true)?;
    // Deserialization skips unknown fields while reading through the blob in
    // chunks, including payloads that precede the status in the saved JSON.
    let event: Event = match serde_json::from_reader(BufReader::new(blob)) {
        Ok(event) => event,
        Err(error) if error.is_io() => return Err(error.into()),
        Err(_) => return Ok(()),
    };
    let Event {
        kind: EventKind::NativeSubagentEntry,
        id: Some(scope),
        item: Some(item),
    } = event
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
