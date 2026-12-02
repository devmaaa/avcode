//! Preserve oversized legacy rows without making another whole copy of their body.

use rusqlite::{Connection, MAIN_DB, params, types::ToSqlOutput};

use crate::tool_payload::REVIEW_BYTES;

// These are the predicates of the former partial indexes. The covering scans
// carry forward old turn boundaries without opening the old bodies.
const LARGE_BOUNDARIES: &str = "CASE
    WHEN (thread_id, seq) IN (
        SELECT thread_id, seq FROM thread_log INDEXED BY thread_turn_starts
        WHERE CASE WHEN json_valid(event_json)
            THEN json_extract(event_json, '$.type') IN ('user_message', 'engine_message')
                 AND json_type(event_json, '$.text') = 'text'
            ELSE 0 END
    ) THEN 1
    WHEN (thread_id, seq) IN (
        SELECT thread_id, seq FROM thread_log INDEXED BY thread_turn_ends
        WHERE CASE WHEN json_valid(event_json)
            THEN json_extract(event_json, '$.type') = 'turn_end'
                 AND json_type(event_json, '$.reason') = 'text'
            ELSE 0 END
    ) THEN 3
    ELSE 0 END";

pub(super) fn copy_log(connection: &Connection, had_turn_indexes: bool) -> rusqlite::Result<()> {
    let class = if had_turn_indexes {
        LARGE_BOUNDARIES
    } else {
        "0"
    };
    let query = format!(
        "SELECT thread_id, seq, octet_length(event_json), time_ms, {class}
         FROM thread_log WHERE octet_length(event_json) > ?1",
    );
    let mut insert = connection.prepare(
        "INSERT INTO thread_log_new (thread_id, seq, event_json, time_ms, read_class)
         VALUES (?1, ?2, zeroblob(?3), ?4, ?5)",
    )?;
    copy(
        connection,
        &query,
        "thread_log",
        "thread_log_new",
        |row, thread, seq, bytes| {
            insert.insert(params![
                thread,
                seq,
                bytes,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(4)?
            ])
        },
    )
}

pub(super) fn copy_originals(connection: &Connection) -> rusqlite::Result<()> {
    let query = "SELECT thread_id, seq, octet_length(event_json)
                 FROM tool_payloads WHERE octet_length(event_json) > ?1";
    if !connection.prepare(query)?.exists([REVIEW_BYTES])? {
        return Ok(());
    }
    // The original writer limits saved originals to REVIEW_BYTES. Keep an
    // oversized legacy original if present, using a rowid for incremental I/O.
    connection.execute_batch(
        "DROP TABLE tool_payloads_new;
         CREATE TABLE tool_payloads_new (
           thread_id TEXT NOT NULL,
           seq INTEGER NOT NULL,
           event_json ANY NOT NULL,
           codec INTEGER NOT NULL DEFAULT 0,
           decoded_bytes INTEGER,
           PRIMARY KEY (thread_id, seq),
           FOREIGN KEY (thread_id, seq) REFERENCES thread_log_new(thread_id, seq) ON DELETE CASCADE
         ) STRICT;",
    )?;
    let mut insert = connection.prepare(
        "INSERT INTO tool_payloads_new (thread_id, seq, event_json)
         VALUES (?1, ?2, zeroblob(?3))",
    )?;
    copy(
        connection,
        query,
        "tool_payloads",
        "tool_payloads_new",
        |_, thread, seq, bytes| insert.insert(params![thread, seq, bytes]),
    )
}

fn copy(
    connection: &Connection,
    selection: &str,
    from: &str,
    to: &str,
    mut insert: impl FnMut(&rusqlite::Row<'_>, &ToSqlOutput<'_>, i64, i64) -> rusqlite::Result<i64>,
) -> rusqlite::Result<()> {
    // The old tables are WITHOUT ROWID. SQLite reads one body of those tables
    // at a time. The new zeroblob avoids a second full body in the new row.
    let mut body = connection.prepare(&format!(
        "SELECT CAST(event_json AS BLOB) FROM {from} WHERE thread_id = ?1 AND seq = ?2",
    ))?;
    let mut read = connection.prepare(selection)?;
    let mut rows = read.query([REVIEW_BYTES])?;
    while let Some(row) = rows.next()? {
        let thread = ToSqlOutput::Borrowed(row.get_ref(0)?);
        let seq = row.get::<_, i64>(1)?;
        let rowid = insert(row, &thread, seq, row.get(2)?)?;
        let mut output = connection.blob_open(MAIN_DB, to, "event_json", rowid, false)?;
        body.query_row(params![thread, seq], |row| {
            output.write_all_at(row.get_ref(0)?.as_blob()?, 0)
        })?;
    }
    Ok(())
}
