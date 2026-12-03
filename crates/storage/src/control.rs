//! The control facts used by a thread task, independent of item reduction.

pub(crate) mod delegation;
mod grants;
mod memory;
mod native;
mod prepare;
mod tools;

use avcode_events::{PermissionMode, Seq, ThreadEvent, ThreadId, ThreadLogEntry};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

pub use memory::MemoryControl;
pub use native::NativeOwner;
pub use tools::{OpenTool, open_tool_order};

use crate::error::{sqlite_integer, unsigned_integer};
use crate::{StorageError, Store};

pub(crate) const VERSION: i64 = 1;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct ControlSummary {
    #[serde(skip)]
    pub last: Option<Seq>,
    pub turn: Option<Seq>,
    pub logged_mode: PermissionMode,
    pub waiting_mode: Option<PermissionMode>,
    pub reported_model: Option<String>,
    pub session_scope: Option<Seq>,
}

impl ControlSummary {
    pub fn observe(&mut self, entry: &ThreadLogEntry) {
        self.last = Some(entry.seq);
        match &entry.event {
            event if event.opens_turn() => self.turn = Some(entry.seq),
            ThreadEvent::TurnEnd { .. } => self.turn = None,
            ThreadEvent::ThreadModelReported { model } => {
                self.reported_model = (!model.is_empty()).then(|| model.clone());
            }
            ThreadEvent::ModelChoiceChanged { .. } => self.reported_model = None,
            ThreadEvent::HarnessSessionReset => {
                self.session_scope = Some(entry.seq);
                self.reported_model = None;
            }
            ThreadEvent::PermissionModeChanged { effective, .. } => {
                self.logged_mode = known(*effective);
                self.waiting_mode = None;
            }
            ThreadEvent::PermissionModeWaiting { requested } => {
                self.waiting_mode = Some(known(*requested));
            }
            _ => {}
        }
    }

    fn changes(event: &ThreadEvent) -> bool {
        event.opens_turn()
            || matches!(
                event,
                ThreadEvent::TurnEnd { .. }
                    | ThreadEvent::ThreadModelReported { .. }
                    | ThreadEvent::ModelChoiceChanged { .. }
                    | ThreadEvent::HarnessSessionReset
                    | ThreadEvent::PermissionModeChanged { .. }
                    | ThreadEvent::PermissionModeWaiting { .. }
            )
    }
}

fn known(mode: PermissionMode) -> PermissionMode {
    match mode {
        PermissionMode::Unknown => PermissionMode::ReadOnly,
        mode => mode,
    }
}

impl Store {
    pub fn control_summary(&self, id: &ThreadId) -> Result<Option<ControlSummary>, StorageError> {
        read(&self.connection, id.as_str())
    }
}

pub(crate) fn init(connection: &Connection, id: &str) -> Result<(), StorageError> {
    connection.execute(
        "UPDATE threads SET control_version = ?2 WHERE id = ?1",
        params![id, VERSION],
    )?;
    Ok(())
}

pub(crate) fn read(
    connection: &Connection,
    id: &str,
) -> Result<Option<ControlSummary>, StorageError> {
    read_version(connection, id, VERSION)
}

fn read_version(
    connection: &Connection,
    id: &str,
    version: i64,
) -> Result<Option<ControlSummary>, StorageError> {
    let row = connection
        .prepare_cached(
            "SELECT control_version, control_last_seq, control_json FROM threads WHERE id = ?1",
        )?
        .query_row([id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<i64>>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .optional()?
        .ok_or_else(|| StorageError::ThreadNotFound(ThreadId::new(id)))?;
    if row.0 != version {
        return Ok(None);
    }
    let mut summary: ControlSummary = serde_json::from_str(&row.2)?;
    summary.last = row
        .1
        .map(|seq| unsigned_integer(1, seq).map(Seq))
        .transpose()?;
    Ok(Some(summary))
}

pub(crate) struct Fold {
    summary: ControlSummary,
    changed: bool,
}

impl Fold {
    pub(crate) fn new(summary: ControlSummary) -> Self {
        Self {
            summary,
            changed: false,
        }
    }

    pub(crate) fn observe(
        &mut self,
        connection: &Connection,
        id: &str,
        entry: &ThreadLogEntry,
    ) -> Result<(), StorageError> {
        grants::observe(connection, id, entry)?;
        delegation::observe(connection, id, entry)?;
        native::observe(connection, id, &self.summary, entry)?;
        tools::observe(connection, id, self.summary.turn, entry)?;
        self.summary.observe(entry);
        self.changed |= ControlSummary::changes(&entry.event);
        Ok(())
    }

    pub(crate) fn save(self, connection: &Connection, id: &str) -> Result<(), StorageError> {
        let last = self
            .summary
            .last
            .map(|seq| sqlite_integer("seq", seq.0))
            .transpose()?;
        let json = self
            .changed
            .then(|| serde_json::to_string(&self.summary))
            .transpose()?;
        connection.prepare_cached(
            "UPDATE threads SET control_last_seq = ?2, control_json = coalesce(?3, control_json) WHERE id = ?1",
        )?.execute(params![id, last, json])?;
        Ok(())
    }
}
