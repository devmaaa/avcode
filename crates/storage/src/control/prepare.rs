//! Builds the control facts from bounded forward slices for an older thread.

use avcode_events::{Seq, ThreadId, ThreadLogEntry};
use rusqlite::{Connection, TransactionBehavior, params};

use crate::error::sqlite_integer;
use crate::frame::Decoder;
use crate::{StorageError, Store};

use super::{ControlSummary, Fold, VERSION, read_version};

const PREPARING: i64 = -VERSION;
const PAGE_ROWS: i64 = 256;
const SEQUENTIAL_PAGE_ROWS: i64 = 128;
const SLICE_BYTES: usize = 1024 * 1024;
const SLICE_WORK: std::time::Duration = std::time::Duration::from_millis(5);

impl Store {
    /// Leaves committed preparation in the durable WAL for the next open.
    pub fn retain_preparation_wal_on_close(&self) -> Result<(), StorageError> {
        self.connection.set_db_config(
            rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE,
            true,
        )?;
        Ok(())
    }

    pub fn prepare_control(&mut self, thread: &ThreadId) -> Result<ControlSummary, StorageError> {
        loop {
            if let Some(summary) =
                prepare_slice(&mut self.connection, thread.as_str(), SEQUENTIAL_PAGE_ROWS)?
            {
                return Ok(summary);
            }
        }
    }

    /// Applies at most one page and saves the cursor before releasing the writer.
    /// A ready thread only reads its saved summary.
    pub fn prepare_control_slice(
        &mut self,
        thread: &ThreadId,
    ) -> Result<Option<ControlSummary>, StorageError> {
        #[cfg(feature = "test-support")]
        let started = std::time::Instant::now();
        self.connection.busy_timeout(std::time::Duration::ZERO)?;
        let result = prepare_slice(&mut self.connection, thread.as_str(), PAGE_ROWS);
        self.connection.busy_timeout(crate::BUSY_TIMEOUT)?;
        #[cfg(feature = "test-support")]
        crate::read_counts::measure_slice(&self.connection, started.elapsed());
        result
    }

    /// Folds the old unfinished turn one bounded slice at a time.
    pub fn fold_legacy_restart(
        &self,
        thread: &ThreadId,
        after: Option<Seq>,
        mut observe: impl FnMut(&ThreadLogEntry),
    ) -> Result<(), StorageError> {
        let snapshot = self.connection.unchecked_transaction()?;
        let mut after = after.map_or(0, |seq| i64::try_from(seq.0).unwrap_or(i64::MAX));
        let mut statement = snapshot.prepare_cached(concat!(
            "SELECT seq, time_ms, CASE WHEN octet_length(event_json) <= ?3 THEN event_json END, ",
            "codec, decoded_bytes, read_class FROM thread_log ",
            "WHERE thread_id = ?1 AND seq > ?2 AND NOT EXISTS (",
            "SELECT 1 FROM oversized_native_entries WHERE thread_id = ?1 AND seq = thread_log.seq) ",
            "ORDER BY seq LIMIT 128"
        ))?;
        let mut decoder = Decoder::default();
        loop {
            let mut rows = statement.query(params![
                thread.as_str(),
                after,
                crate::tool_payload::REVIEW_BYTES
            ])?;
            let mut count = 0;
            while let Some(row) = rows.next()? {
                let entry = crate::thread_log::decode_entry(
                    row,
                    &mut decoder,
                    crate::tool_payload::REVIEW_BYTES as usize,
                )?;
                #[cfg(feature = "test-support")]
                crate::read_counts::measure(self, std::slice::from_ref(&entry));
                observe(&entry);
                after = row.get(0)?;
                count += 1;
            }
            if count < 128 {
                return Ok(());
            }
        }
    }
}

fn prepare_slice(
    connection: &mut Connection,
    id: &str,
    page_rows: i64,
) -> Result<Option<ControlSummary>, StorageError> {
    if let Some(ready) = super::read(connection, id)? {
        return Ok(Some(ready));
    }
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some(ready) = super::read(&transaction, id)? {
        return Ok(Some(ready));
    }
    start(&transaction, id)?;
    let summary = read_version(&transaction, id, PREPARING)?.ok_or(StorageError::IntegrityCheck)?;
    let done = scan(&transaction, id, summary, page_rows)?;
    let ready = if done {
        transaction.execute("DELETE FROM native_restart_work WHERE thread_id = ?1", [id])?;
        transaction.execute(
            "UPDATE threads SET control_version = ?2 WHERE id = ?1",
            params![id, VERSION],
        )?;
        super::read(&transaction, id)?
    } else {
        None
    };
    transaction.commit()?;
    Ok(ready)
}

fn start(transaction: &Connection, id: &str) -> Result<(), StorageError> {
    let reset = transaction.execute(
        "UPDATE threads SET control_version = ?2, control_json = '{}', control_last_seq = NULL
         WHERE id = ?1 AND control_version NOT IN (?2, ?3)",
        params![id, PREPARING, VERSION],
    )?;
    if reset != 0 {
        for sql in [
            "DELETE FROM thread_grants WHERE thread_id = ?1",
            "DELETE FROM pending_thread_grants WHERE thread_id = ?1",
            "DELETE FROM native_owners WHERE thread_id = ?1",
            "DELETE FROM open_tools WHERE thread_id = ?1",
            "DELETE FROM delegation_refusals WHERE thread_id = ?1",
        ] {
            transaction.execute(sql, [id])?;
        }
    }
    Ok(())
}

fn scan(
    connection: &Connection,
    id: &str,
    summary: ControlSummary,
    page_rows: i64,
) -> Result<bool, StorageError> {
    let limit = crate::tool_payload::REVIEW_BYTES;
    let mut statement = connection.prepare_cached(
        "SELECT seq, time_ms, CASE WHEN octet_length(event_json) <= ?3 THEN event_json END,
                codec, decoded_bytes, read_class, rowid,
                coalesce(decoded_bytes, octet_length(event_json))
         FROM thread_log WHERE thread_id = ?1 AND seq > ?2 ORDER BY seq LIMIT ?4",
    )?;
    let after = sqlite_integer("seq", summary.last.map_or(0, |seq| seq.0))?;
    let mut rows = statement.query(params![id, after, limit, page_rows])?;
    let mut decoder = Decoder::default();
    let mut fold = Fold::new(summary);
    let mut count = 0;
    let mut bytes = 0usize;
    let started = std::time::Instant::now();
    while let Some(row) = rows.next()? {
        bytes = bytes.saturating_add(usize::try_from(row.get::<_, i64>(7)?).unwrap_or(usize::MAX));
        let mut entry = crate::thread_log::decode_entry(row, &mut decoder, limit as usize)?;
        if matches!(entry.event, avcode_events::ThreadEvent::LogEntryUnreadable)
            && row.get::<_, i64>(3)? == 0
            && row.get_ref(2)?.data_type() == rusqlite::types::Type::Null
            && let Some(event) =
                crate::native_restart::read_oversized_native(connection, row.get(6)?)?
        {
            entry.event = event;
        }
        #[cfg(feature = "test-support")]
        crate::read_counts::measure_connection(connection, std::slice::from_ref(&entry));
        fold.observe(connection, id, &entry)?;
        count += 1;
        if bytes >= SLICE_BYTES || started.elapsed() >= SLICE_WORK {
            fold.save(connection, id)?;
            return Ok(false);
        }
    }
    fold.save(connection, id)?;
    Ok(count < page_rows)
}

#[cfg(test)]
mod tests {
    use std::process::{Command, exit};

    use super::*;

    #[test]
    fn interrupted_preparation_keeps_the_committed_cursor() {
        const ENV: &str = "AVCODE_TEST_CONTROL_PREPARATION";
        let id = ThreadId::new("old");
        if let Some(path) = std::env::var_os(ENV) {
            let mut store = Store::open(path).unwrap();
            assert!(store.prepare_control_slice(&id).unwrap().is_none());
            exit(73);
        }
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("threads.sqlite");
        let store = Store::open(&path).unwrap();
        store
            .connection
            .execute_batch(
                r#"INSERT INTO threads (id, driver_json, title, created_at_ms, updated_at_ms)
               VALUES ('old','{"driver":"scripted","script":"tour"}','Old',1,1);
               WITH RECURSIVE source(seq) AS (
                 SELECT 1 UNION ALL SELECT seq + 1 FROM source WHERE seq < 257
               )
               INSERT INTO thread_log (thread_id, seq, time_ms, event_json)
               SELECT 'old', seq, seq, '{"type":"message_chunk","text":"saved"}' FROM source;"#,
            )
            .unwrap();
        drop(store);
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "control::prepare::tests::interrupted_preparation_keeps_the_committed_cursor",
            ])
            .env(ENV, &path)
            .output()
            .unwrap();
        assert_eq!(child.status.code(), Some(73), "{child:?}");
        let mut reopened = Store::open(&path).unwrap();
        assert!(reopened.control_summary(&id).unwrap().is_none());
        let cursor = read_version(&reopened.connection, id.as_str(), PREPARING)
            .unwrap()
            .unwrap();
        assert!(cursor.last.is_some_and(|last| last.0 <= PAGE_ROWS as u64));
        assert_eq!(reopened.prepare_control(&id).unwrap().last, Some(Seq(257)));
        assert_eq!(reopened.read_after(&id, None).unwrap().len(), 257);
    }
}
