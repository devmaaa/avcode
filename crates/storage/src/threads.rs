use avcode_events::{PermissionMode, Seq, ThreadId, ThreadInfo, ThreadLogEntry, ThreadSummary};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, Row, Transaction, TransactionBehavior, ffi, params};
use serde::de::DeserializeOwned;

use crate::error::{sqlite_integer, unsigned_integer};
use crate::thread_log::{append_entries, rebuild_projection};
use crate::{StorageError, Store, ThreadProjection};

/// The thread tree, listing and resume information for one thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadRecord {
    pub info: ThreadInfo,
    pub harness_session_id: Option<String>,
    pub title: String,
    /// The model selected for the thread, if known.
    pub model: Option<String>,
    /// The working directory as a UTF-8 path, if selected for the thread.
    pub working_directory: Option<String>,
    /// The last effective mode from the log. An empty log starts in Ask.
    pub permission_mode: PermissionMode,
    /// Milliseconds since the Unix epoch.
    pub created_at_ms: u64,
    /// Latest recorded activity, in milliseconds since the Unix epoch.
    pub updated_at_ms: u64,
    pub projection: ThreadProjection,
}

const THREAD_COLUMNS: &str = "id, parent_id, driver_json, harness_session_id, title,
                             model, working_directory, created_at_ms, updated_at_ms,
                             permission_mode_json, activity_json, pending_permissions_json,
                             unread, pinned, archived, title_is_manual, derived_title,
                             turn_started_at_ms, turn_started_seq, last_attention_seq,
                             read_through_seq, summary_updated_at_ms, delegations_json,
                             delegated_harness_json, pending_questions_json, active_tools_json,
                             reasoning_level, model_choice_json, last_turn_end_json,
                             stop_requested";

impl ThreadRecord {
    pub fn summary(&self) -> ThreadSummary {
        let state = &self.projection;
        ThreadSummary {
            info: self.info.clone(),
            title: self.title.clone(),
            model: self.model.clone(),
            reasoning_level: state.reasoning_level.clone(),
            model_choice: state.model_choice.clone(),
            last_turn_end: state.last_turn_end,
            stop_requested: state.stop_requested,
            working_directory: self.working_directory.clone(),
            permission_mode: self.permission_mode,
            created_at_ms: self.created_at_ms,
            updated_at_ms: state.updated_at_ms.unwrap_or(self.created_at_ms),
            activity_order: state.activity_order,
            activity: if !state.has_live_turn()
                && state
                    .delegations
                    .is_some_and(|delegations| delegations.unfinished > 0)
            {
                avcode_events::ThreadActivity::WaitingForChildren
            } else {
                state.activity
            },
            pending_permissions: state.pending_permissions.clone(),
            pending_questions: state.pending_questions.clone(),
            unread: state.unread,
            pinned: state.pinned,
            archived: state.archived,
            title_is_manual: state.title_is_manual,
            turn_started_at_ms: state.turn_started_at_ms,
            active_step: state
                .active_tools
                .iter()
                .rfind(|tool| !tool.background)
                .and_then(|tool| tool.title.clone()),
            last_attention_seq: state.last_attention_seq,
            delegations: state.delegations,
            delegated_harness: state.delegated_harness,
        }
    }
}

impl Store {
    /// Reports whether a thread id has been assigned, even after deletion.
    pub fn used_thread_id(&self, id: &ThreadId) -> Result<bool, StorageError> {
        Ok(self
            .connection
            .prepare_cached("SELECT EXISTS (SELECT 1 FROM used_thread_ids WHERE id = ?1)")?
            .query_row([id.as_str()], |row| row.get(0))?)
    }

    /// Creates a thread with an empty log. Its parent must already exist.
    pub fn create_thread(&mut self, thread: &ThreadRecord) -> Result<(), StorageError> {
        self.create_thread_with_entries(thread, &[]).map(drop)
    }

    /// Creates the thread and its first log entry together.
    pub fn create_thread_with_entry(
        &mut self,
        thread: &ThreadRecord,
        entry: &ThreadLogEntry,
    ) -> Result<(), StorageError> {
        self.create_thread_with_entries(thread, std::slice::from_ref(entry))
            .map(drop)
    }

    /// Creates a thread and its initial entries in one transaction.
    pub fn create_thread_with_entries(
        &mut self,
        thread: &ThreadRecord,
        entries: &[ThreadLogEntry],
    ) -> Result<ThreadSummary, StorageError> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let summary = Self::create_thread_entries(&transaction, thread, entries)?;
        transaction.commit()?;
        Ok(summary)
    }

    pub(crate) fn create_thread_entries(
        transaction: &Transaction<'_>,
        thread: &ThreadRecord,
        entries: &[ThreadLogEntry],
    ) -> Result<ThreadSummary, StorageError> {
        Self::insert_thread(transaction, thread)?;
        let reserved = transaction
            .prepare_cached(
                "INSERT INTO used_thread_ids (id) VALUES (?1) ON CONFLICT(id) DO NOTHING",
            )?
            .execute([thread.info.id.as_str()])?;
        if reserved == 0 {
            return Err(StorageError::ThreadAlreadyExists(thread.info.id.clone()));
        }
        crate::control::init(transaction, thread.info.id.as_str())?;
        write_projection(transaction, thread)?;
        advance_activity_order(transaction, &thread.info.id)?;
        let entries: Vec<_> = entries
            .iter()
            .map(|entry| (&thread.info.id, entry))
            .collect();
        append_entries(transaction, &entries)?;
        Ok(read_record(transaction, &thread.info.id)?
            .ok_or_else(|| StorageError::ThreadNotFound(thread.info.id.clone()))?
            .summary())
    }

    fn insert_thread(connection: &Connection, thread: &ThreadRecord) -> Result<(), StorageError> {
        let id = &thread.info.id;
        let parent = thread.info.parent.as_ref();
        if parent == Some(id) {
            return Err(StorageError::InvalidParent(id.clone()));
        }
        if let Some(parent) = parent
            && let Some(parent_record) = read_record(connection, parent)?
            && parent_record.projection.archived
        {
            return Err(StorageError::ArchivedParent(parent.clone()));
        }
        let driver_json = serde_json::to_string(&thread.info.driver)?;
        let created_at = sqlite_integer("created_at_ms", thread.created_at_ms)?;
        let updated_at = sqlite_integer("updated_at_ms", thread.updated_at_ms)?;
        let inserted = connection.execute(
            "INSERT INTO threads (
                id, parent_id, driver_json, harness_session_id, title,
                model, working_directory, created_at_ms, updated_at_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT (id) DO NOTHING",
            params![
                id.as_str(),
                parent.map(ThreadId::as_str),
                driver_json,
                thread.harness_session_id,
                thread.title,
                thread.model,
                thread.working_directory,
                created_at,
                updated_at,
            ],
        );
        match inserted {
            Ok(0) => Err(StorageError::ThreadAlreadyExists(id.clone())),
            Ok(_) => Ok(()),
            Err(error) => {
                if let Some(parent) = parent
                    && error.sqlite_error().map(|error| error.extended_code)
                        == Some(ffi::SQLITE_CONSTRAINT_FOREIGNKEY)
                {
                    return Err(StorageError::InvalidParent(parent.clone()));
                }
                Err(error.into())
            }
        }
    }

    /// Looks up one thread, including the information needed to resume it.
    pub fn thread(&self, id: &ThreadId) -> Result<Option<ThreadRecord>, StorageError> {
        read_record(&self.connection, id)
    }

    /// Lists threads in descending order of activity, with ties ordered by id.
    pub fn list_threads(&self) -> Result<Vec<ThreadRecord>, StorageError> {
        list_records(&self.connection)
    }

    /// Records the id assigned by the harness for later resume.
    pub fn set_harness_session_id(
        &mut self,
        id: &ThreadId,
        session_id: &str,
        time_ms: u64,
    ) -> Result<(), StorageError> {
        self.update_thread(
            "UPDATE threads SET harness_session_id = ?2, updated_at_ms = max(updated_at_ms, ?3)
             WHERE id = ?1",
            id,
            session_id,
            time_ms,
        )
    }

    pub fn set_title(
        &mut self,
        id: &ThreadId,
        title: &str,
        time_ms: u64,
    ) -> Result<(), StorageError> {
        self.update_thread(
            "UPDATE threads SET title = ?2, updated_at_ms = max(updated_at_ms, ?3) WHERE id = ?1",
            id,
            title,
            time_ms,
        )
    }

    fn update_thread(
        &mut self,
        sql: &str,
        id: &ThreadId,
        value: &str,
        time_ms: u64,
    ) -> Result<(), StorageError> {
        let time = sqlite_integer("time_ms", time_ms)?;
        if self
            .connection
            .execute(sql, params![id.as_str(), value, time])?
            == 0
        {
            return Err(StorageError::ThreadNotFound(id.clone()));
        }
        Ok(())
    }
}

pub(crate) fn read_record(
    connection: &Connection,
    id: &ThreadId,
) -> Result<Option<ThreadRecord>, StorageError> {
    read_record_before(connection, id, None)
}

pub(crate) fn read_record_before(
    connection: &Connection,
    id: &ThreadId,
    before: Option<Seq>,
) -> Result<Option<ThreadRecord>, StorageError> {
    let sql = format!("SELECT {THREAD_COLUMNS}, activity_order FROM threads WHERE id = ?1");
    let mut statement = connection.prepare_cached(&sql)?;
    let mut rows = statement.query([id.as_str()])?;
    rows.next()?
        .map(|row| read_thread(connection, row, before))
        .transpose()
}

pub(crate) fn list_records(connection: &Connection) -> Result<Vec<ThreadRecord>, StorageError> {
    list_records_with_order(connection, "activity_order")
}

pub(crate) fn list_records_before_activity(
    connection: &Connection,
) -> Result<Vec<ThreadRecord>, StorageError> {
    list_records_with_order(connection, "0")
}

fn list_records_with_order(
    connection: &Connection,
    activity_column: &str,
) -> Result<Vec<ThreadRecord>, StorageError> {
    let sql = format!(
        "SELECT {THREAD_COLUMNS}, {activity_column} AS position FROM threads ORDER BY position DESC, id"
    );
    let mut statement = connection.prepare_cached(&sql)?;
    let mut rows = statement.query([])?;
    let mut threads = Vec::new();
    while let Some(row) = rows.next()? {
        threads.push(read_thread(connection, row, None)?);
    }
    Ok(threads)
}

pub(crate) fn write_projection(
    connection: &Connection,
    record: &ThreadRecord,
) -> Result<(), StorageError> {
    let state = &record.projection;
    connection
        .prepare_cached(
            "UPDATE threads SET title = ?2, permission_mode_json = ?3, activity_json = ?4,
         pending_permissions_json = ?5, unread = ?6, pinned = ?7, archived = ?8,
         title_is_manual = ?9, derived_title = ?10, turn_started_at_ms = ?11,
         turn_started_seq = ?12, last_attention_seq = ?13, read_through_seq = ?14,
         summary_updated_at_ms = ?15, model = ?16, delegated_harness_json = ?17,
         pending_questions_json = ?18, active_tools_json = ?19, reasoning_level = ?20,
         model_choice_json = ?21, last_turn_end_json = ?22, stop_requested = ?23
         WHERE id = ?1",
        )?
        .execute(params![
            record.info.id.as_str(),
            record.title,
            serde_json::to_string(&record.permission_mode)?,
            serde_json::to_string(&state.activity)?,
            serde_json::to_string(&state.pending_permissions)?,
            state.unread,
            state.pinned,
            state.archived,
            state.title_is_manual,
            state.derived_title,
            optional_integer("turn_started_at_ms", state.turn_started_at_ms)?,
            optional_integer("turn_started_seq", state.turn_started_seq.map(|seq| seq.0))?,
            optional_integer(
                "last_attention_seq",
                state.last_attention_seq.map(|seq| seq.0)
            )?,
            optional_integer("read_through_seq", state.read_through.map(|seq| seq.0))?,
            optional_integer("summary_updated_at_ms", state.updated_at_ms)?,
            record.model,
            state
                .delegated_harness
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?,
            serde_json::to_string(&state.pending_questions)?,
            serde_json::to_string(&state.active_tools)?,
            state.reasoning_level,
            (!state.model_choice.is_harness_default())
                .then(|| serde_json::to_string(&state.model_choice))
                .transpose()?,
            state
                .last_turn_end
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?,
            state.stop_requested,
        ])?;
    Ok(())
}

fn optional_integer(field: &'static str, value: Option<u64>) -> Result<Option<i64>, StorageError> {
    value.map(|value| sqlite_integer(field, value)).transpose()
}

fn read_thread(
    connection: &Connection,
    row: &Row<'_>,
    before: Option<Seq>,
) -> Result<ThreadRecord, StorageError> {
    // The stored driver stays untouched. A damaged row can still be listed
    // and read, while the engine refuses to open an unknown driver.
    let driver = row
        .get_ref(2)?
        .as_str()
        .ok()
        .and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or(avcode_events::DriverSpec::Unknown);
    let mut json = ProjectionJson::default();
    let mut record = ThreadRecord {
        info: ThreadInfo {
            id: ThreadId(row.get(0)?),
            parent: row.get::<_, Option<String>>(1)?.map(ThreadId),
            driver,
        },
        harness_session_id: row.get(3)?,
        title: row.get(4)?,
        model: row.get(5)?,
        working_directory: row.get(6)?,
        created_at_ms: unsigned_integer(7, row.get(7)?)?,
        updated_at_ms: unsigned_integer(8, row.get(8)?)?,
        permission_mode: json.read(row, 9)?.unwrap_or_default(),
        projection: ThreadProjection {
            activity: json.read(row, 10)?.unwrap_or_default(),
            pending_permissions: json.read(row, 11)?.unwrap_or_default(),
            unread: row.get(12)?,
            pinned: row.get(13)?,
            archived: row.get(14)?,
            title_is_manual: row.get(15)?,
            derived_title: row.get(16)?,
            turn_started_at_ms: read_optional_integer(row, 17)?,
            turn_started_seq: read_optional_integer(row, 18)?.map(Seq),
            last_attention_seq: read_optional_integer(row, 19)?.map(Seq),
            read_through: read_optional_integer(row, 20)?.map(Seq),
            updated_at_ms: read_optional_integer(row, 21)?,
            pending_questions: json.read(row, 24)?.unwrap_or_default(),
            active_tools: json.read(row, 25)?.unwrap_or_default(),
            activity_order: unsigned_integer(30, row.get(30)?)?,
            reasoning_level: row.get(26)?,
            model_choice: json.read(row, 27)?.unwrap_or_default(),
            last_turn_end: json.read(row, 28)?,
            stop_requested: read_flag(row, 29)?,
            delegations: json.read(row, 22)?,
            delegated_harness: json.read(row, 23)?,
        },
    };
    if json.malformed {
        rebuild_projection(connection, &mut record, before)?;
    }
    Ok(record)
}

#[derive(Default)]
struct ProjectionJson {
    malformed: bool,
}

impl ProjectionJson {
    fn read<T: DeserializeOwned>(
        &mut self,
        row: &Row<'_>,
        column: usize,
    ) -> rusqlite::Result<Option<T>> {
        match row.get_ref(column)? {
            ValueRef::Null => return Ok(None),
            ValueRef::Text(bytes) => {
                if let Ok(projection) = serde_json::from_slice(bytes) {
                    return Ok(Some(projection));
                }
            }
            _ => {}
        }
        self.malformed = true;
        Ok(None)
    }
}

/// A flag column: 1 is set. NULL, 0 and any value a newer avcode wrote read
/// as not set.
fn read_flag(row: &Row<'_>, column: usize) -> rusqlite::Result<bool> {
    Ok(matches!(row.get_ref(column)?, ValueRef::Integer(1)))
}

fn read_optional_integer(row: &Row<'_>, column: usize) -> rusqlite::Result<Option<u64>> {
    row.get::<_, Option<i64>>(column)?
        .map(|value| unsigned_integer(column, value))
        .transpose()
}

pub(crate) fn advance_activity_order(
    connection: &Connection,
    id: &ThreadId,
) -> Result<(), StorageError> {
    connection.prepare_cached(
        "UPDATE threads SET activity_order = (SELECT coalesce(max(activity_order), 0) + 1 FROM threads)
         WHERE id = ?1",
    )?.execute([id.as_str()])?;
    Ok(())
}
