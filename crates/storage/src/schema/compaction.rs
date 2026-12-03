//! Reclaim the pages freed by the store upgrade when the disk has room.

use std::path::Path;

use rusqlite::Connection;

use super::STARTUP_SPACE_MARGIN;

pub(super) fn run(
    connection: &Connection,
    path: &Path,
    notice: impl FnMut(),
) -> Result<(), crate::StorageError> {
    let result = compact(connection, || available_bytes(path).ok(), notice)
        .map_err(crate::StorageError::from);
    if let Err(error) = result {
        if error.additional_space_to_open().is_some() {
            if let Err(cleanup) = checkpoint(connection) {
                log::warn!("could not truncate the WAL of the failed compaction: {cleanup}");
            }
            return Err(error);
        }
        // The schema is already committed and SQLite can reuse its free pages.
        log::warn!("thread database compaction deferred: {error}");
    }
    Ok(())
}

pub(super) fn compact(
    connection: &Connection,
    available: impl FnOnce() -> Option<u64>,
    mut notice: impl FnMut(),
) -> rusqlite::Result<()> {
    let pending: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM thread_store_maintenance)",
        [],
        |row| row.get(0),
    )?;
    if !pending {
        return Ok(());
    }
    if pragma(connection, "freelist_count")? != 0 {
        let bytes = database_bytes(connection)?;
        if available()
            .is_none_or(|free| free < bytes.saturating_mul(2).saturating_add(STARTUP_SPACE_MARGIN))
        {
            return Ok(());
        }
        let busy: bool =
            connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
        if busy {
            return Ok(());
        }
        notice();
        connection.execute_batch("VACUUM")?;
        #[cfg(test)]
        super::compact_tests::interrupt_compaction("vacuum-committed");
        connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    }
    // A crash after VACUUM leaves an empty freelist, so restart clears the
    // marker without repeating the copy.
    connection.execute("DELETE FROM thread_store_maintenance", [])?;
    Ok(())
}

fn pragma(connection: &Connection, name: &str) -> rusqlite::Result<u64> {
    connection.pragma_query_value(None, name, |row| {
        crate::error::unsigned_integer(0, row.get(0)?)
    })
}

pub(super) fn database_bytes(connection: &Connection) -> rusqlite::Result<u64> {
    Ok(pragma(connection, "page_count")?.saturating_mul(pragma(connection, "page_size")?))
}

/// Truncate only after SQLite reports that no writer or reader blocked it.
pub(super) fn checkpoint(connection: &Connection) -> rusqlite::Result<()> {
    let busy: bool =
        connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
    if busy {
        return Err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
            None,
        ));
    }
    Ok(())
}

#[cfg(unix)]
pub(super) fn available_bytes(path: &Path) -> std::io::Result<u64> {
    let fs = rustix::fs::statvfs(path)?;
    Ok(fs.f_bavail.saturating_mul(fs.f_frsize))
}

#[cfg(not(unix))]
pub(super) fn available_bytes(_path: &Path) -> std::io::Result<u64> {
    Err(std::io::ErrorKind::Unsupported.into())
}
