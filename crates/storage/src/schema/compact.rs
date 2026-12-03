//! Streaming rebuild from the text log and tool originals.

use rusqlite::{
    Transaction, params,
    types::{ToSqlOutput, ValueRef},
};

use crate::StorageError;
use crate::frame::Encoder;
use crate::replay::entry_body_limit;
use crate::tool_payload::REVIEW_BYTES;

pub(super) fn rebuild(
    transaction: &Transaction<'_>,
    had_turn_indexes: bool,
) -> Result<(), StorageError> {
    transaction.execute_batch(include_str!("015_compact_thread_store.sql"))?;
    let mut encoder = Encoder::default();
    copy_log(transaction, &mut encoder)?;
    super::large_rows::copy_log(transaction, had_turn_indexes)?;
    #[cfg(test)]
    super::compact_tests::interrupt_compaction("log-copied");
    super::large_rows::copy_originals(transaction)?;
    copy_originals(transaction, &mut encoder)?;
    #[cfg(test)]
    super::compact_tests::interrupt_compaction("originals-copied");
    copy_titles(transaction)?;
    transaction.execute_batch(
        "INSERT INTO thread_store_maintenance
            SELECT 1 WHERE EXISTS (SELECT 1 FROM thread_log);
         DROP TABLE tool_payloads;
         DROP TABLE thread_log;
         ALTER TABLE thread_log_new RENAME TO thread_log;
         ALTER TABLE tool_payloads_new RENAME TO tool_payloads;
         CREATE INDEX thread_turn_starts ON thread_log (thread_id, seq) WHERE read_class = 1;
         CREATE INDEX thread_turn_ends ON thread_log (thread_id, seq) WHERE read_class = 3;
         CREATE INDEX thread_tool_titles_by_tool ON thread_tool_titles (thread_id, scope, tool_id, seq);",
    )?;
    #[cfg(test)]
    super::compact_tests::interrupt_compaction("tables-swapped");
    Ok(())
}

fn copy_log(transaction: &Transaction<'_>, encoder: &mut Encoder) -> rusqlite::Result<()> {
    // Reproduce the three old JSON predicates on the way out of the text schema.
    let mut read = transaction.prepare(
        "SELECT thread_id, seq, time_ms, event_json, CASE WHEN json_valid(event_json) THEN
           CASE
             WHEN json_extract(event_json, '$.type') IN ('user_message', 'engine_message')
               THEN CASE WHEN json_type(event_json, '$.text') = 'text' THEN 1 ELSE 4 END
             WHEN json_extract(event_json, '$.type') IN ('tool_call', 'tool_call_update', 'native_subagent_entry')
               THEN 2
             WHEN json_extract(event_json, '$.type') = 'turn_end'
                 AND json_type(event_json, '$.reason') = 'text' THEN 3
             ELSE 0
           END ELSE 0 END
         FROM thread_log WHERE octet_length(event_json) <= ?1 ORDER BY thread_id, seq",
    )?;
    let mut insert = transaction.prepare(
        "INSERT INTO thread_log_new
             (thread_id, seq, time_ms, event_json, codec, decoded_bytes, read_class)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    let mut rows = read.query([REVIEW_BYTES])?;
    while let Some(row) = rows.next()? {
        let class = row.get(4)?;
        let json = text(row, 3)?;
        let frame = encoder.encode(json, entry_body_limit(class));
        insert.execute(params![
            ToSqlOutput::Borrowed(row.get_ref(0)?),
            row.get::<_, i64>(1)?,
            row.get::<_, i64>(2)?,
            ToSqlOutput::Borrowed(frame.data),
            frame.codec,
            frame.decoded_bytes,
            class,
        ])?;
    }
    Ok(())
}

fn copy_originals(transaction: &Transaction<'_>, encoder: &mut Encoder) -> rusqlite::Result<()> {
    let mut read = transaction.prepare(
        "SELECT thread_id, seq, event_json FROM tool_payloads
                  WHERE octet_length(event_json) <= ?1 ORDER BY thread_id, seq",
    )?;
    let mut insert = transaction.prepare(
        "INSERT INTO tool_payloads_new (thread_id, seq, event_json, codec, decoded_bytes)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    let mut rows = read.query([REVIEW_BYTES])?;
    while let Some(row) = rows.next()? {
        let frame = encoder.encode(text(row, 2)?, REVIEW_BYTES as usize);
        insert.execute(params![
            ToSqlOutput::Borrowed(row.get_ref(0)?),
            row.get::<_, i64>(1)?,
            ToSqlOutput::Borrowed(frame.data),
            frame.codec,
            frame.decoded_bytes,
        ])?;
    }
    Ok(())
}

fn copy_titles(transaction: &Transaction<'_>) -> rusqlite::Result<()> {
    transaction.execute(
        "INSERT INTO thread_tool_titles (thread_id, seq, scope, tool_id, title, terminal)
         SELECT thread_id, seq,
           CASE WHEN json_extract(event_json, '$.type') = 'native_subagent_entry'
                THEN json_extract(event_json, '$.id') END,
           CASE WHEN json_extract(event_json, '$.type') = 'native_subagent_entry'
                THEN json_extract(event_json, '$.item.id')
                ELSE json_extract(event_json, '$.id') END,
           coalesce(json_extract(event_json, '$.item.title'), json_extract(event_json, '$.title')),
           json_extract(event_json, '$.kind') IS 'execute'
         FROM thread_log WHERE CASE
           WHEN octet_length(event_json) > ?1 THEN 0
           WHEN json_valid(event_json) THEN (
             (json_extract(event_json, '$.type') IN ('tool_call', 'tool_call_update')
              AND json_type(event_json, '$.id') = 'text'
              AND json_type(event_json, '$.title') = 'text')
             OR (json_extract(event_json, '$.type') = 'native_subagent_entry'
                 AND json_type(event_json, '$.id') = 'text'
                 AND json_extract(event_json, '$.item.type') IN ('tool_call', 'tool_call_update')
                 AND json_type(event_json, '$.item.id') = 'text'
                 AND json_type(event_json, '$.item.title') = 'text')
         ) ELSE 0 END;",
        [REVIEW_BYTES],
    )?;
    Ok(())
}

fn text<'a>(row: &'a rusqlite::Row<'_>, column: usize) -> rusqlite::Result<&'a [u8]> {
    let value = row.get_ref(column)?;
    match value {
        ValueRef::Text(bytes) => Ok(bytes),
        _ => Err(rusqlite::Error::InvalidColumnType(
            column,
            "event_json".into(),
            value.data_type(),
        )),
    }
}
