//! Saved assignment endings and launch refusals used to reconcile a ledger.

use avcode_events::{
    DelegationError, DelegationId, DelegationResult, DelegationState, Seq, ThreadEvent, ThreadId,
    ThreadLogEntry,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::error::sqlite_integer;
use crate::{StorageError, Store};

#[derive(Clone, Debug)]
pub struct AssignmentResult {
    pub opening: Seq,
    pub result: DelegationResult,
}

impl Store {
    pub fn assignment_result(
        &self,
        thread: &ThreadId,
        start: Seq,
    ) -> Result<Option<DelegationResult>, StorageError> {
        let stored: Option<String> = self
            .connection
            .prepare_cached(
                "SELECT result_json FROM assignment_results WHERE thread_id = ?1 AND opening = ?2",
            )?
            .query_row(
                params![
                    thread.as_str(),
                    sqlite_integer("assignment opening", start.0)?
                ],
                |row| row.get(0),
            )
            .optional()?;
        stored
            .map(|json| serde_json::from_str(&json).map_err(StorageError::from))
            .transpose()
    }

    pub fn remember_assignment_result(
        &mut self,
        thread: &ThreadId,
        result: &AssignmentResult,
    ) -> Result<(), StorageError> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        save(&transaction, thread, result)?;
        transaction.commit()?;
        Ok(())
    }

    pub fn delegation_refusal(
        &self,
        thread: &ThreadId,
        delegation: &DelegationId,
        after: Seq,
    ) -> Result<Option<DelegationError>, StorageError> {
        let stored: Option<String> = self.connection.prepare_cached(
            "SELECT error_json FROM delegation_refusals WHERE thread_id = ?1 AND delegation_id = ?2 AND seq > ?3",
        )?.query_row(params![thread.as_str(), delegation.0, sqlite_integer("after", after.0)?], |row| row.get(0)).optional()?;
        stored
            .map(|json| serde_json::from_str(&json).map_err(StorageError::from))
            .transpose()
    }
}

pub(crate) fn save(
    connection: &Connection,
    thread: &ThreadId,
    result: &AssignmentResult,
) -> Result<(), StorageError> {
    connection
        .prepare_cached(
            "INSERT INTO assignment_results VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING",
        )?
        .execute(params![
            thread.as_str(),
            sqlite_integer("assignment opening", result.opening.0)?,
            serde_json::to_string(&result.result)?
        ])?;
    Ok(())
}

pub(super) fn observe(
    connection: &Connection,
    thread: &str,
    entry: &ThreadLogEntry,
) -> Result<(), StorageError> {
    if let ThreadEvent::DelegationChanged {
        delegation,
        state: DelegationState::Rejected { error },
    } = &entry.event
    {
        connection
            .prepare_cached("INSERT OR REPLACE INTO delegation_refusals VALUES (?1, ?2, ?3, ?4)")?
            .execute(params![
                thread,
                delegation.0,
                sqlite_integer("refusal sequence", entry.seq.0)?,
                serde_json::to_string(error)?
            ])?;
    }
    Ok(())
}
