//! SQLite file identity and numbered, forward-only migrations.

use std::path::Path;

use rusqlite::{Connection, Transaction, TransactionBehavior};

use crate::StorageError;

mod compact;
mod compaction;
mod copy_contents;
pub(crate) mod copy_retirement;
mod large_rows;
pub(crate) mod upgrade_copy;

pub(crate) const STARTUP_SPACE_MARGIN: u64 = 64 * 1024 * 1024;

const APPLICATION_ID: i32 = 0x4156_4344; // AVCD
const MIGRATIONS: &[(i32, &str)] = &[
    (1, include_str!("schema/001_threads_and_logs.sql")),
    (2, include_str!("schema/002_thread_indexes.sql")),
    (3, include_str!("schema/003_permission_mode.sql")),
    (4, include_str!("schema/004_thread_projection.sql")),
    (5, include_str!("schema/005_delegations.sql")),
    (
        6,
        include_str!("schema/006_activity_and_turn_boundaries.sql"),
    ),
    (7, include_str!("schema/007_used_thread_ids.sql")),
    (8, include_str!("schema/008_pending_questions.sql")),
    (9, include_str!("schema/009_active_tools.sql")),
    (
        10,
        include_str!("schema/010_model_choice_and_catalogues.sql"),
    ),
    (11, include_str!("schema/011_tool_payloads.sql")),
    (12, include_str!("schema/012_last_turn_end.sql")),
    (13, include_str!("schema/013_fill_last_turn_end.sql")),
    (14, include_str!("schema/014_stop_requested.sql")),
];
const COMPACT_VERSION: i32 = 15;
const CHECKPOINT_VERSION: i32 = 16;
const DELETION_VERSION: i32 = 17;
const NATIVE_WORK_VERSION: i32 = 18;
const OVERSIZED_NATIVE_VERSION: i32 = 19;
const CURRENT_VERSION: i32 = 20;

#[cfg(test)]
mod compact_tests;
#[cfg(test)]
mod control_tests;
#[cfg(test)]
mod frame_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod upgrade_tests;

pub(crate) fn check_integrity(connection: &Connection) -> Result<(), StorageError> {
    version(connection)?;
    // Event JSON is checked during replay so one malformed row remains readable
    // as a marker. This check covers SQLite's structure before any write.
    connection.pragma_update(None, "ignore_check_constraints", true)?;
    let result = connection.query_row("PRAGMA quick_check(1)", [], |row| row.get::<_, String>(0));
    connection.pragma_update(None, "ignore_check_constraints", false)?;
    if result? != "ok" {
        return Err(StorageError::IntegrityCheck);
    }
    Ok(())
}

pub(crate) fn require_current(connection: &Connection) -> Result<(), StorageError> {
    if version(connection)? == CURRENT_VERSION {
        Ok(())
    } else {
        Err(StorageError::ReadOnly)
    }
}

fn migrate(connection: &mut Connection, notice: impl FnMut()) -> Result<(), StorageError> {
    // Another opener may have migrated while we waited for the write lock.
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    migrate_transaction(&transaction, notice)?;
    transaction.commit()?;
    #[cfg(test)]
    compact_tests::interrupt_compaction("migration-committed");
    Ok(())
}

pub(crate) fn open(
    connection: &mut Connection,
    path: &Path,
    mut notice: impl FnMut(Option<&Path>),
) -> Result<(), StorageError> {
    let previous = version(connection)?;
    if (1..COMPACT_VERSION).contains(&previous) {
        upgrade(connection, path, previous, &mut notice)?;
    } else {
        migrate(connection, || {})?;
    }
    let mode: String = connection.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
    if mode != "wal" {
        return Err(StorageError::JournalMode(mode));
    }
    if previous >= COMPACT_VERSION && upgrade_copy::copy_is_present(path) {
        check_links(connection)?;
    }
    compaction::run(connection, path, || notice(None))?;
    Ok(())
}

fn upgrade(
    connection: &mut Connection,
    path: &Path,
    previous: i32,
    mut notice: impl FnMut(Option<&Path>),
) -> Result<(), StorageError> {
    let data_version = |connection: &Connection| {
        connection.pragma_query_value(None, "data_version", |row| row.get::<_, i64>(0))
    };
    let before = data_version(connection)?;
    let copy = upgrade_copy::UpgradeCopy::prepare(path, connection)?;
    compaction::checkpoint(connection)?;
    #[cfg(test)]
    upgrade_tests::interrupt_copy("checkpointed")?;
    let result = (|| {
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if data_version(&transaction)? != before {
            // A non-avcode writer committed between the checkpoint and our lock.
            // Retry with a new checkpoint before cloning the main file.
            return Err(StorageError::Locked(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                None,
            )));
        }
        check_links(&transaction)?;
        notice(Some(copy.path()));
        copy.save(&transaction, previous)?;
        migrate_transaction(&transaction, || {})?;
        transaction.commit()?;
        #[cfg(test)]
        compact_tests::interrupt_compaction("migration-committed");
        Ok::<_, StorageError>(())
    })();
    if result
        .as_ref()
        .is_err_and(|error| error.additional_space_to_open().is_some())
        && let Err(error) = compaction::checkpoint(connection)
    {
        log::warn!("could not truncate the WAL of the failed thread store upgrade: {error}");
    }
    result
}

fn check_links(connection: &Connection) -> Result<(), StorageError> {
    if connection.prepare("PRAGMA foreign_key_check")?.exists([])? {
        return Err(StorageError::IntegrityCheck);
    }
    Ok(())
}

fn migrate_transaction(
    transaction: &Transaction<'_>,
    mut notice: impl FnMut(),
) -> Result<(), StorageError> {
    let version = version(transaction)?;
    if version == 0 {
        let has_schema: bool = transaction.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*')",
            [],
            |row| row.get(0),
        )?;
        if has_schema {
            return Err(StorageError::WrongDatabase);
        }
        transaction.pragma_update(None, "application_id", APPLICATION_ID)?;
    }
    for &(next, migration) in MIGRATIONS.iter().filter(|(next, _)| *next > version) {
        apply_before_compaction(transaction, next, migration).map_err(schema_error)?;
        transaction.pragma_update(None, "user_version", next)?;
    }
    if version < COMPACT_VERSION {
        if version != 0 {
            notice();
        }
        compact::rebuild(transaction, version >= 6).map_err(schema_error)?;
        transaction.pragma_update(None, "user_version", COMPACT_VERSION)?;
    }
    if version < CHECKPOINT_VERSION {
        transaction.execute_batch(include_str!("schema/016_terminal_checkpoints.sql"))?;
        transaction.pragma_update(None, "user_version", CHECKPOINT_VERSION)?;
    }
    if version < DELETION_VERSION {
        transaction.execute_batch(include_str!("schema/017_deleted_thread_sequences.sql"))?;
        transaction.pragma_update(None, "user_version", DELETION_VERSION)?;
    }
    if version < NATIVE_WORK_VERSION {
        transaction.execute_batch(include_str!("schema/018_native_restart_work.sql"))?;
    }
    if version < OVERSIZED_NATIVE_VERSION {
        transaction.execute_batch(include_str!("schema/019_oversized_native_entries.sql"))?;
        crate::native_restart::backfill(transaction, version < NATIVE_WORK_VERSION)?;
        transaction.pragma_update(None, "user_version", OVERSIZED_NATIVE_VERSION)?;
    }
    if version < CURRENT_VERSION {
        transaction.execute_batch(include_str!("schema/020_thread_control.sql"))?;
        transaction.pragma_update(None, "user_version", CURRENT_VERSION)?;
    }
    if version < 4 {
        crate::thread_log::backfill_projections(transaction).map_err(schema_error)?;
        // The oldest databases derive their summary timestamps in the backfill.
        transaction.execute_batch(
            "WITH ordered AS MATERIALIZED (
                SELECT id, row_number() OVER (
                    ORDER BY coalesce(summary_updated_at_ms, created_at_ms), id DESC
                ) AS position FROM threads
            )
            UPDATE threads SET activity_order = (SELECT position FROM ordered WHERE ordered.id = threads.id);",
        )?;
    }
    crate::replay::validate_schema(transaction)
        .map_err(StorageError::from)
        .map_err(schema_error)?;
    transaction
        .prepare(
            "SELECT thread_id, seq, event_json, codec, decoded_bytes FROM tool_payloads LIMIT 0",
        )
        .map_err(StorageError::from)
        .map_err(schema_error)?;
    transaction
        .prepare("SELECT thread_id, seq, scope, tool_id, title, terminal FROM thread_tool_titles LIMIT 0")
        .map_err(StorageError::from)
        .map_err(schema_error)?;
    transaction
        .prepare("SELECT thread_id, scope, tool_id, content, before_seq FROM terminal_checkpoints LIMIT 0")
        .map_err(StorageError::from)
        .map_err(schema_error)?;
    crate::threads::list_records(transaction).map_err(schema_error)?;
    transaction
        .prepare("SELECT key_json, catalogue_json FROM harness_catalogues LIMIT 0")
        .map_err(StorageError::from)
        .map_err(schema_error)?;
    transaction
        .prepare("SELECT id, deleted_through_seq FROM used_thread_ids LIMIT 0")
        .map_err(StorageError::from)
        .map_err(schema_error)?;
    transaction
        .prepare("SELECT scope, kind, tool_id, first_seq FROM native_restart_work LIMIT 0")
        .map_err(StorageError::from)
        .map_err(schema_error)?;
    transaction
        .prepare("SELECT thread_id, seq FROM oversized_native_entries LIMIT 0")
        .map_err(StorageError::from)
        .map_err(schema_error)?;
    Ok(())
}

fn apply_before_compaction(
    transaction: &Transaction<'_>,
    next: i32,
    migration: &str,
) -> Result<(), StorageError> {
    if next == 6 {
        // The rebuild creates numbered turn indexes. There is no need to
        // parse the old table to create the indexes we would immediately drop.
        let (activity, _) = migration
            .split_once("CREATE INDEX thread_turn_starts")
            .ok_or(StorageError::IntegrityCheck)?;
        transaction.execute_batch(activity)?;
    } else if next == 13 {
        // Apply the original backfill to the bodies that can be opened within
        // the migration's byte budget.
        let limit = crate::tool_payload::REVIEW_BYTES;
        transaction.execute_batch(&format!(
            "CREATE TEMP VIEW thread_log AS
             SELECT thread_id, seq, CASE WHEN octet_length(event_json) <= {limit}
                  THEN event_json END AS event_json
             FROM main.thread_log;",
        ))?;
        transaction.execute_batch(migration)?;
        transaction.execute_batch("DROP VIEW temp.thread_log;")?;
    } else {
        transaction.execute_batch(migration)?;
    }
    Ok(())
}

fn schema_error(error: StorageError) -> StorageError {
    match &error {
        StorageError::Sqlite(error)
            if error.sqlite_error_code() == Some(rusqlite::ErrorCode::Unknown) =>
        {
            StorageError::IntegrityCheck
        }
        _ => error,
    }
}

fn version(connection: &Connection) -> Result<i32, StorageError> {
    let (version, application_id): (i32, i32) = connection.query_row(
        "SELECT user_version, application_id FROM pragma_user_version(), pragma_application_id()",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if application_id == APPLICATION_ID && version > CURRENT_VERSION {
        return Err(StorageError::NewerSchema {
            found: version,
            supported: CURRENT_VERSION,
        });
    }
    match (version, application_id) {
        (0, 0) | (1..=CURRENT_VERSION, APPLICATION_ID) => Ok(version),
        _ => Err(StorageError::WrongDatabase),
    }
}
