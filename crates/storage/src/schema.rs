//! SQLite file identity and numbered, forward-only migrations.

use rusqlite::{Connection, Transaction, TransactionBehavior};

use crate::StorageError;

mod compact;
mod compaction;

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
const CURRENT_VERSION: i32 = 15;

#[cfg(test)]
mod compact_tests;
#[cfg(test)]
mod tests;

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

pub(crate) fn migrate(
    connection: &mut Connection,
    notice: impl FnMut(),
) -> Result<(), StorageError> {
    // Another opener may have migrated while we waited for the write lock.
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    migrate_transaction(&transaction, notice)?;
    transaction.commit()?;
    #[cfg(test)]
    compact_tests::interrupt_compaction("migration-committed");
    Ok(())
}

pub(crate) fn compact_if_pending(
    connection: &Connection,
    path: &std::path::Path,
    notice: impl FnMut(),
) {
    compaction::run(connection, path, notice);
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
        transaction
            .execute_batch(migration)
            .map_err(StorageError::from)
            .map_err(schema_error)?;
        transaction.pragma_update(None, "user_version", next)?;
    }
    if version < 15 {
        if version != 0 {
            notice();
        }
        compact::rebuild(transaction).map_err(schema_error)?;
        transaction.pragma_update(None, "user_version", 15)?;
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
    crate::threads::list_records(transaction).map_err(schema_error)?;
    transaction
        .prepare("SELECT key_json, catalogue_json FROM harness_catalogues LIMIT 0")
        .map_err(StorageError::from)
        .map_err(schema_error)?;
    transaction
        .prepare("SELECT id FROM used_thread_ids LIMIT 0")
        .map_err(StorageError::from)
        .map_err(schema_error)?;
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
