//! Builds the control facts from bounded forward slices for an older thread.

use avcode_events::{Seq, ThreadId, ThreadLogEntry};
use rusqlite::{Connection, TransactionBehavior, params};

use crate::error::sqlite_integer;
use crate::frame::Decoder;
use crate::{StorageError, Store};

use super::{ControlSummary, Fold, VERSION, read_version};

const PREPARING: i64 = -VERSION;
const PAGE_ROWS: i64 = 128;

impl Store {
    pub fn prepare_control(&mut self, thread: &ThreadId) -> Result<ControlSummary, StorageError> {
        if let Some(summary) = self.control_summary(thread)? {
            return Ok(summary);
        }
        let id = thread.as_str();
        start(&mut self.connection, id)?;
        loop {
            let transaction = self
                .connection
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            let Some(summary) = read_version(&transaction, id, PREPARING)? else {
                return super::read(&transaction, id)?.ok_or(StorageError::IntegrityCheck);
            };
            let next = scan(&transaction, id, summary)?;
            if next {
                transaction
                    .execute("DELETE FROM native_restart_work WHERE thread_id = ?1", [id])?;
                transaction.execute(
                    "UPDATE threads SET control_version = ?2 WHERE id = ?1",
                    params![id, VERSION],
                )?;
            }
            transaction.commit()?;
            if next {
                return self
                    .control_summary(thread)?
                    .ok_or(StorageError::IntegrityCheck);
            }
        }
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

fn start(connection: &mut Connection, id: &str) -> Result<(), StorageError> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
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
    transaction.commit()?;
    Ok(())
}

fn scan(connection: &Connection, id: &str, summary: ControlSummary) -> Result<bool, StorageError> {
    let limit = crate::tool_payload::REVIEW_BYTES;
    let mut statement = connection.prepare_cached(
        "SELECT seq, time_ms, CASE WHEN octet_length(event_json) <= ?3 THEN event_json END,
                codec, decoded_bytes, read_class, rowid
         FROM thread_log WHERE thread_id = ?1 AND seq > ?2 ORDER BY seq LIMIT ?4",
    )?;
    let after = sqlite_integer("seq", summary.last.map_or(0, |seq| seq.0))?;
    let mut rows = statement.query(params![id, after, limit, PAGE_ROWS])?;
    let mut decoder = Decoder::default();
    let mut fold = Fold::new(summary);
    let mut count = 0;
    while let Some(row) = rows.next()? {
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
    }
    fold.save(connection, id)?;
    Ok(count < PAGE_ROWS)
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
            start(&mut store.connection, id.as_str()).unwrap();
            let transaction = store.connection.transaction().unwrap();
            let summary = read_version(&transaction, id.as_str(), PREPARING)
                .unwrap()
                .unwrap();
            assert!(!scan(&transaction, id.as_str(), summary).unwrap());
            transaction.commit().unwrap();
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
        assert_eq!(cursor.last, Some(Seq(128)));
        assert_eq!(reopened.prepare_control(&id).unwrap().last, Some(Seq(257)));
        assert_eq!(reopened.read_after(&id, None).unwrap().len(), 257);
    }
}
