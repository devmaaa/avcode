//! Thread management under one SQLite write transaction.

use std::collections::HashSet;

use avcode_events::ThreadId;
use rusqlite::{Connection, TransactionBehavior};

use crate::thread_log::last_seq;
use crate::threads::{advance_activity_order, read_record, write_projection};
use crate::{StorageError, Store, ThreadChange, ThreadRecord};

const SUBTREE: &str = "WITH RECURSIVE subtree(id) AS (
    SELECT id FROM threads WHERE id = ?1
    UNION SELECT t.id FROM threads t JOIN subtree s ON t.parent_id = s.id
)";

impl Store {
    /// Lists the root and its descendants without loading their logs.
    pub fn subtree_ids(&self, root: &ThreadId) -> Result<Vec<ThreadId>, StorageError> {
        subtree_ids(&self.connection, root)
    }

    pub fn change_thread(
        &mut self,
        thread: &ThreadId,
        change: &ThreadChange,
        time_ms: u64,
    ) -> Result<(), StorageError> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let root = require_thread(&transaction, thread)?;
        if matches!(change, ThreadChange::Archive(false))
            && let Some(parent) = &root.info.parent
            && require_thread(&transaction, parent)?.projection.archived
        {
            return Err(StorageError::ArchivedParent(parent.clone()));
        }
        let records = if matches!(change, ThreadChange::Archive(_)) {
            subtree_records(&transaction, thread)?
        } else {
            vec![root]
        };
        for mut record in records {
            let before = record.clone();
            let last = if matches!(change, ThreadChange::Read(_) | ThreadChange::Unread) {
                last_seq(&transaction, &record.info.id)?
            } else {
                None
            };
            change.apply(&mut record, last, time_ms);
            if record != before {
                write_projection(&transaction, &record)?;
                if matches!(change, ThreadChange::Rename(_)) {
                    advance_activity_order(&transaction, &record.info.id)?;
                }
            }
        }
        transaction.commit()?;
        Ok(())
    }

    /// Deletes all logs and records in the subtree in one transaction.
    /// A storage failure can leave a stopped turn marked live on disk.
    pub fn delete_subtree(
        &mut self,
        thread: &ThreadId,
        stopped_on_save: &HashSet<ThreadId>,
    ) -> Result<Vec<ThreadId>, StorageError> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let records = subtree_records(&transaction, thread)?;
        for record in &records {
            if record.projection.has_live_turn() && !stopped_on_save.contains(&record.info.id) {
                return Err(StorageError::SubtreeTurnRunning(thread.clone()));
            }
        }
        transaction.execute(
            &format!(
                "{SUBTREE} UPDATE used_thread_ids SET deleted_through_seq = coalesce(
                    (SELECT max(seq) FROM thread_log WHERE thread_id = used_thread_ids.id), 0)
                 WHERE id IN (SELECT id FROM subtree)"
            ),
            [thread.as_str()],
        )?;
        transaction.execute(
            &format!(
                "{SUBTREE} DELETE FROM thread_log WHERE thread_id IN (SELECT id FROM subtree)"
            ),
            [thread.as_str()],
        )?;
        transaction.execute(
            &format!("{SUBTREE} DELETE FROM threads WHERE id IN (SELECT id FROM subtree)"),
            [thread.as_str()],
        )?;
        transaction.commit()?;
        Ok(records.into_iter().map(|record| record.info.id).collect())
    }
}

fn subtree_ids(connection: &Connection, thread: &ThreadId) -> Result<Vec<ThreadId>, StorageError> {
    let query = format!("{SUBTREE} SELECT id FROM subtree ORDER BY id");
    let mut statement = connection.prepare_cached(&query)?;
    let ids = statement
        .query_map([thread.as_str()], |row| row.get(0).map(ThreadId))?
        .collect::<Result<Vec<_>, _>>()?;
    if ids.is_empty() {
        return Err(StorageError::ThreadNotFound(thread.clone()));
    }
    Ok(ids)
}

fn subtree_records(
    connection: &Connection,
    thread: &ThreadId,
) -> Result<Vec<ThreadRecord>, StorageError> {
    subtree_ids(connection, thread)?
        .iter()
        .map(|id| require_thread(connection, id))
        .collect()
}

fn require_thread(
    connection: &Connection,
    thread: &ThreadId,
) -> Result<ThreadRecord, StorageError> {
    read_record(connection, thread)?.ok_or_else(|| StorageError::ThreadNotFound(thread.clone()))
}
