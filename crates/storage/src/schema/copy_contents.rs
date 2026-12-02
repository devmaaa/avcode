//! Verify every table in a previous-schema copy without retaining its rows.

use rusqlite::{Connection, params, types::ValueRef};
use sha2::{Digest, Sha256};

use crate::frame::Decoder;
use crate::tool_payload::REVIEW_BYTES;

pub(super) fn counts(connection: &Connection) -> rusqlite::Result<Vec<(String, i64)>> {
    tables(connection)?
        .into_iter()
        .map(|table| {
            let sql = format!("SELECT count(*) FROM {}", identifier(&table));
            connection.query_row(&sql, [], |row| Ok((table, row.get(0)?)))
        })
        .collect()
}

/// A retry may see a complete copy from an interrupted attempt. Compare exact
/// logical content before trusting it, including a source that was since edited.
pub(super) fn same(source: &Connection, copy: &Connection) -> rusqlite::Result<bool> {
    Ok(digest(source)? == digest(copy)?)
}

/// Compare the copied entries and originals with the current log at their saved addresses.
pub(super) fn same_log_prefix(
    current: &Connection,
    copy: &Connection,
    thread: &str,
    last: i64,
    has_originals: bool,
) -> rusqlite::Result<bool> {
    let log = same_saved_rows(current, copy, thread, last, ("thread_log", "time_ms"))?;
    Ok(log
        && (!has_originals
            || same_saved_rows(current, copy, thread, last, ("tool_payloads", "0"))?))
}

fn same_saved_rows(
    current: &Connection,
    copy: &Connection,
    thread: &str,
    last: i64,
    (table, time): (&str, &str),
) -> rusqlite::Result<bool> {
    let columns =
        format!("seq, {time}, CASE WHEN octet_length(event_json) <= ?3 THEN event_json END");
    let range = format!("FROM {table} WHERE thread_id = ?1 AND seq <= ?2 ORDER BY seq");
    let mut previous = copy.prepare_cached(&format!("SELECT {columns} {range}"))?;
    let mut latest =
        current.prepare_cached(&format!("SELECT {columns}, codec, decoded_bytes {range}"))?;
    let mut old = previous.query(params![thread, last, REVIEW_BYTES])?;
    let mut new = latest.query(params![thread, last, REVIEW_BYTES])?;
    let mut decoder = Decoder::default();
    let limit = REVIEW_BYTES as usize;
    while let Some(saved) = old.next()? {
        let Some(found) = new.next()? else {
            return Ok(false);
        };
        let ValueRef::Text(bytes) = saved.get_ref(2)? else {
            // A too-large or unreadable body cannot establish equivalence.
            return Ok(false);
        };
        if saved.get_ref(0)? != found.get_ref(0)?
            || saved.get_ref(1)? != found.get_ref(1)?
            || decoder.read(found, 2, limit, limit)? != Some(bytes)
        {
            return Ok(false);
        }
    }
    Ok(new.next()?.is_none())
}

fn digest(connection: &Connection) -> rusqlite::Result<[u8; 32]> {
    let mut digest = Sha256::new();
    for table in tables(connection)? {
        let mut columns = connection
            .prepare("SELECT name FROM pragma_table_info(?1) WHERE pk > 0 ORDER BY pk")?;
        let keys = columns
            .query_map([&table], |row| row.get::<_, String>(0))?
            .map(|key| key.map(|name| identifier(&name)))
            .collect::<Result<Vec<_>, _>>()?;
        let table = identifier(&table);
        let order = keys.join(", ");
        let sql = if keys.is_empty() {
            format!("SELECT * FROM {table} ORDER BY rowid")
        } else {
            format!("SELECT * FROM {table} ORDER BY {order}")
        };
        let mut query = connection.prepare(&sql)?;
        let columns = query.column_count();
        let mut rows = query.query([])?;
        field(&mut digest, 0, table.as_bytes());
        while let Some(row) = rows.next()? {
            for column in 0..columns {
                match row.get_ref(column)? {
                    ValueRef::Null => field(&mut digest, 1, &[]),
                    ValueRef::Integer(value) => field(&mut digest, 2, &value.to_le_bytes()),
                    ValueRef::Real(value) => field(&mut digest, 3, &value.to_le_bytes()),
                    ValueRef::Text(value) => field(&mut digest, 4, value),
                    ValueRef::Blob(value) => field(&mut digest, 5, value),
                }
            }
        }
    }
    Ok(digest.finalize().into())
}

fn tables(connection: &Connection) -> rusqlite::Result<Vec<String>> {
    connection
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")?
        .query_map([], |row| row.get(0))?
        .collect()
}

fn identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn field(digest: &mut Sha256, kind: u8, bytes: &[u8]) {
    digest.update([kind]);
    digest.update(bytes.len().to_le_bytes());
    digest.update(bytes);
}
