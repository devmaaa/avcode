//! Exact grant membership and the evidence of a waiting grantable request.

use avcode_events::{
    PermissionOption, PermissionOptionId, PermissionOptionKind, PermissionOutcome,
    PermissionResolver, Seq, ThreadEvent, ThreadId, ThreadLogEntry,
};
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::sqlite_integer;
use crate::{StorageError, Store};

pub(super) fn offered(options: &[PermissionOption]) -> Vec<(PermissionOptionId, bool)> {
    options
        .iter()
        .enumerate()
        .filter(|(_, option)| option.kind == PermissionOptionKind::AllowAlways)
        .map(|(index, option)| {
            let unambiguous = options[..index]
                .iter()
                .find(|earlier| earlier.id == option.id)
                .is_none_or(|earlier| earlier.kind == PermissionOptionKind::AllowAlways);
            (option.id.clone(), unambiguous)
        })
        .collect()
}

impl Store {
    pub fn has_thread_grant(&self, id: &ThreadId, grant: &str) -> Result<bool, StorageError> {
        Ok(self
            .connection
            .prepare_cached("SELECT 1 FROM thread_grants WHERE thread_id = ?1 AND grant = ?2")?
            .exists(params![id.as_str(), grant])?)
    }

    pub fn thread_grant_at(
        &self,
        id: &ThreadId,
        grant: &str,
        opened_through: Option<Seq>,
    ) -> Result<bool, StorageError> {
        let opened_through =
            sqlite_integer("grant open sequence", opened_through.map_or(0, |seq| seq.0))?;
        Ok(self
            .connection
            .prepare_cached(
                "SELECT 1 FROM thread_grants WHERE thread_id = ?1 AND grant = ?2
             AND (first_live_seq IS NOT NULL OR first_seq <= ?3)",
            )?
            .exists(params![id.as_str(), grant, opened_through])?)
    }
}

pub(super) fn observe(
    connection: &Connection,
    thread: &str,
    entry: &ThreadLogEntry,
) -> Result<(), StorageError> {
    match &entry.event {
        ThreadEvent::PermissionRequest {
            id,
            options,
            grant: Some(grant),
            ..
        } => {
            let options = serde_json::to_string(&offered(options))?;
            connection
                .prepare_cached(
                    "INSERT OR REPLACE INTO pending_thread_grants VALUES (?1, ?2, ?3, ?4)",
                )?
                .execute(params![thread, id.0, grant, options])?;
        }
        ThreadEvent::PermissionResolved { id, outcome, by } => {
            let request = connection.prepare_cached(
                "DELETE FROM pending_thread_grants WHERE thread_id = ?1 AND request = ?2 RETURNING grant, options",
            )?.query_row(params![thread, id.0], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
            .optional()?;
            if let (
                Some((grant, options)),
                PermissionResolver::Person,
                PermissionOutcome::Selected { option },
            ) = (request, by, outcome)
                && let Some((_, live)) =
                    serde_json::from_str::<Vec<(PermissionOptionId, bool)>>(&options)?
                        .into_iter()
                        .find(|(offered, _)| offered == option)
            {
                let seq = sqlite_integer("grant sequence", entry.seq.0)?;
                connection.prepare_cached(
                    "INSERT INTO thread_grants VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT DO UPDATE SET first_live_seq = coalesce(first_live_seq, excluded.first_live_seq)
                     WHERE first_live_seq IS NULL",
                )?.execute(params![thread, grant, seq, live.then_some(seq)])?;
            }
        }
        ThreadEvent::TurnEnd { .. } => {
            connection
                .prepare_cached("DELETE FROM pending_thread_grants WHERE thread_id = ?1")?
                .execute([thread])?;
        }
        _ => {}
    }
    Ok(())
}
