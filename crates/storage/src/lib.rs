//! The durable list of threads and their thread logs.
//!
//! A store owns one SQLite connection. Its operations are blocking, and a
//! successful write means SQLite committed it. Open separate stores at the
//! same path to read and write from different threads of execution.

mod catalogues;
mod delegation;
mod error;
mod frame;
mod log_facts;
mod management;
mod projection;
mod replay;
mod schema;
mod thread_log;
mod thread_title;
mod threads;
mod tool_payload;

#[cfg(test)]
mod tests;

use std::path::Path;
use std::time::Duration;

use rusqlite::Connection;

pub use delegation::{
    DelegationAssignment, DelegationCohort, DelegationLedger, DelegationReceipt, DelegationWrite,
    SavedDelegationLedger,
};
pub use error::StorageError;
pub use projection::{
    ThreadChange, ThreadProjection, affects_summary, immediately_resolved, project, title_of_tool,
};
pub use replay::{
    MAX_REPLAY_ENTRIES, MAX_REPLAY_ENTRY_BYTES, MAX_REPLAY_PAGE_BYTES, page_from_entries,
    page_from_indexed_entries,
};
pub use thread_log::MAX_PERMISSION_REVIEW_BYTES;
pub use thread_title::UNTITLED;
pub use threads::ThreadRecord;
pub use tool_payload::{
    TOOL_INLINE_BYTES, ToolReview, bounded_tool_review, permission_original_matches,
    permission_original_required, preview_tool_entry,
};

#[derive(Debug)]
pub struct Store {
    connection: Connection,
}

impl Store {
    /// Opens an existing committed store for reads without running startup maintenance.
    pub fn open_read_only(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let connection =
            Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        connection.pragma_update(None, "trusted_schema", false)?;
        schema::require_current(&connection)?;
        Ok(Self { connection })
    }

    /// Opens or creates a store in an existing directory and upgrades its schema.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        Self::open_with_upgrade_notice(path, || {})
    }

    /// Calls `upgrading` before rebuilding a saved store or reclaiming its pages.
    pub fn open_with_upgrade_notice(
        path: impl AsRef<Path>,
        upgrading: impl FnOnce(),
    ) -> Result<Self, StorageError> {
        let path = path.as_ref();
        let mut upgrading = Some(upgrading);
        let mut notice = || {
            if let Some(upgrading) = upgrading.take() {
                upgrading();
            }
        };
        let mut connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(2))?;
        connection.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA trusted_schema = OFF;
             PRAGMA fullfsync = ON;
             PRAGMA synchronous = EXTRA;
             PRAGMA temp_store = FILE;",
        )?;
        // EXTRA also syncs the directory for migrations in rollback journal
        // mode. Once in WAL mode it has the same behavior as FULL.
        schema::check_integrity(&connection)?;
        if connection.is_readonly(rusqlite::MAIN_DB)? {
            return Err(StorageError::ReadOnly);
        }
        schema::migrate(&mut connection, &mut notice)?;
        let mode: String =
            connection.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
        if mode != "wal" {
            return Err(StorageError::JournalMode(mode));
        }
        schema::compact_if_pending(&connection, path, notice);
        Ok(Self { connection })
    }
}
