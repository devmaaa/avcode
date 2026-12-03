//! Native ownership is scoped by the last saved harness session reset.

use avcode_events::{
    NativeTimelineGapReason, Seq, SubagentStatus, ThreadEvent, ThreadId, ThreadLogEntry,
};
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{sqlite_integer, unsigned_integer};
use crate::{StorageError, Store};

use super::ControlSummary;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NativeOwner {
    pub turn: Option<Seq>,
    pub gap: bool,
}

pub(super) fn association(
    event: &ThreadEvent,
    current: Option<Seq>,
    parent_turn: impl FnOnce(&str) -> Result<Option<Seq>, StorageError>,
) -> Result<Option<(&str, NativeOwner)>, StorageError> {
    let (id, turn, gap) = match event {
        ThreadEvent::Subagent { id, parent, .. } => {
            let parent = parent.as_deref().map(parent_turn).transpose()?.flatten();
            (id, parent.or(current), false)
        }
        ThreadEvent::NativeSubagentEntry {
            id,
            owning_turn_start,
            ..
        } => (id, owning_turn_start.or(current), false),
        ThreadEvent::NativeTimelineGap { id, .. } => (id, None, true),
        _ => return Ok(None),
    };
    Ok(Some((id, NativeOwner { turn, gap })))
}

impl Store {
    pub fn native_owner(
        &self,
        thread: &ThreadId,
        scope: Option<Seq>,
        id: &str,
    ) -> Result<NativeOwner, StorageError> {
        read(&self.connection, thread.as_str(), scope, id)
    }

    pub fn active_native_scopes(&self, thread: &ThreadId) -> Result<Vec<String>, StorageError> {
        let mut statement = self.connection.prepare_cached(
            "SELECT native_id FROM native_owners WHERE thread_id = ?1 AND active_since IS NOT NULL ORDER BY active_since, native_id",
        )?;
        Ok(statement
            .query_map([thread.as_str()], |row| row.get(0))?
            .collect::<Result<_, _>>()?)
    }
}

fn read(
    connection: &Connection,
    thread: &str,
    scope: Option<Seq>,
    id: &str,
) -> Result<NativeOwner, StorageError> {
    let scope = sqlite_integer("native scope", scope.map_or(0, |seq| seq.0))?;
    let row = connection.prepare_cached(
        "SELECT first_turn, has_gap FROM native_owners WHERE thread_id = ?1 AND session_scope = ?2 AND native_id = ?3",
    )?.query_row(params![thread, scope, id], |row| {
        Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, bool>(1)?))
    }).optional()?;
    let (turn, gap) = row.unwrap_or_default();
    Ok(NativeOwner {
        turn: turn
            .map(|seq| unsigned_integer(0, seq).map(Seq))
            .transpose()?,
        gap,
    })
}

pub(super) fn active_change(
    event: &ThreadEvent,
    mut change: impl FnMut(&str, bool) -> Result<(), StorageError>,
) -> Result<(), StorageError> {
    match event {
        ThreadEvent::Subagent { id, status, .. } if *status != SubagentStatus::Unknown => {
            change(
                id,
                matches!(
                    status,
                    SubagentStatus::Started
                        | SubagentStatus::Running
                        | SubagentStatus::RequiresAction
                ),
            )?;
        }
        ThreadEvent::NativeWorkContinues { ids } => {
            for id in ids {
                change(id, true)?;
            }
        }
        ThreadEvent::NativeTimelineGap {
            id,
            reason: NativeTimelineGapReason::DriverDisconnected,
        } => change(id, false)?,
        _ => {}
    }
    Ok(())
}

pub(super) fn observe(
    connection: &Connection,
    thread: &str,
    summary: &ControlSummary,
    entry: &ThreadLogEntry,
) -> Result<(), StorageError> {
    if let Some((id, owner)) = association(&entry.event, summary.turn, |parent| {
        Ok(read(connection, thread, summary.session_scope, parent)?.turn)
    })? && (owner.turn.is_some() || owner.gap)
    {
        let scope = sqlite_integer("native scope", summary.session_scope.map_or(0, |seq| seq.0))?;
        let turn = owner
            .turn
            .map(|seq| sqlite_integer("first_turn", seq.0))
            .transpose()?;
        connection.prepare_cached(
            "INSERT INTO native_owners (thread_id, session_scope, native_id, first_turn, has_gap)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT DO UPDATE SET first_turn = coalesce(first_turn, excluded.first_turn),
                 has_gap = has_gap OR excluded.has_gap
             WHERE (first_turn IS NULL AND excluded.first_turn IS NOT NULL) OR (NOT has_gap AND excluded.has_gap)",
        )?.execute(params![thread, scope, id, turn, owner.gap])?;
    }
    active_change(&entry.event, |id, active| {
        if active {
            connection.prepare_cached(
                "INSERT INTO native_owners (thread_id, session_scope, native_id, active_since)
                 SELECT ?1, ?2, ?3, ?4 WHERE NOT EXISTS (
                     SELECT 1 FROM native_owners WHERE thread_id = ?1 AND native_id = ?3 AND active_since IS NOT NULL)
                 ON CONFLICT DO UPDATE SET active_since = excluded.active_since",
            )?.execute(params![thread, sqlite_integer("scope", summary.session_scope.map_or(0, |seq| seq.0))?,
                id, sqlite_integer("seq", entry.seq.0)?])?;
        } else {
            connection.prepare_cached(
                "UPDATE native_owners SET active_since = NULL WHERE thread_id = ?1 AND native_id = ?2 AND active_since IS NOT NULL",
            )?.execute(params![thread, id])?;
        }
        Ok(())
    })
}
