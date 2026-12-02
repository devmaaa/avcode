use std::error::Error;
use std::fmt;

use avcode_events::{Seq, ThreadId};
use rusqlite::ErrorCode;

/// A store operation could not be completed.
#[derive(Debug)]
#[non_exhaustive]
pub enum StorageError {
    Locked(rusqlite::Error),
    Corrupt(rusqlite::Error),
    IntegrityCheck,
    Full(rusqlite::Error),
    InsufficientSpace {
        additional_bytes: u64,
    },
    UpgradeCopyConflict(std::path::PathBuf),
    Io(std::io::Error),
    ReadOnly,
    NewerSchema {
        found: i32,
        supported: i32,
    },
    WrongDatabase,
    JournalMode(String),
    ThreadNotFound(ThreadId),
    ThreadAlreadyExists(ThreadId),
    InvalidParent(ThreadId),
    ArchivedParent(ThreadId),
    SubtreeTurnRunning(ThreadId),
    SequenceMismatch {
        thread: ThreadId,
        expected: Seq,
        actual: Seq,
    },
    IntegerOutOfRange {
        field: &'static str,
        value: u64,
    },
    InvalidJson(serde_json::Error),
    Sqlite(rusqlite::Error),
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Locked(_) => f.write_str("the thread database is locked"),
            Self::Corrupt(_) | Self::IntegrityCheck => {
                f.write_str("the thread database is corrupt or unreadable as SQLite")
            }
            Self::Full(_) => f.write_str("the thread database or its disk is full"),
            Self::InsufficientSpace { additional_bytes } => {
                write!(
                    f,
                    "free {additional_bytes} more bytes for the thread store upgrade"
                )
            }
            Self::UpgradeCopyConflict(path) => {
                write!(
                    f,
                    "the previous thread store copy at {} needs attention",
                    path.display()
                )
            }
            Self::Io(error) => write!(f, "thread database file operation failed: {error}"),
            Self::ReadOnly => f.write_str("the thread database is read-only"),
            Self::NewerSchema { found, supported } => {
                write!(
                    f,
                    "thread database schema {found} requires a newer avcode (supports up to {supported})"
                )
            }
            Self::WrongDatabase => f.write_str("the SQLite file is not an avcode thread database"),
            Self::JournalMode(mode) => write!(f, "could not enable SQLite WAL mode (got {mode})"),
            Self::ThreadNotFound(thread) => write!(f, "thread {thread} does not exist"),
            Self::ThreadAlreadyExists(thread) => write!(f, "thread {thread} already exists"),
            Self::InvalidParent(parent) => write!(f, "thread {parent} cannot be used as a parent"),
            Self::ArchivedParent(parent) => write!(f, "thread {parent} is archived"),
            Self::SubtreeTurnRunning(thread) => {
                write!(f, "thread {thread} or a descendant has a running turn")
            }
            Self::SequenceMismatch {
                thread,
                expected,
                actual,
            } => {
                write!(
                    f,
                    "thread {thread}: entry {actual} appended where {expected} was expected"
                )
            }
            Self::IntegerOutOfRange { field, value } => {
                write!(
                    f,
                    "{field} value {value} is outside the SQLite INTEGER range"
                )
            }
            // A JSON error can include content from a thread log.
            Self::InvalidJson(_) => f.write_str("could not encode or decode thread data as JSON"),
            Self::Sqlite(error) => write!(f, "thread database operation failed: {error}"),
        }
    }
}

impl Error for StorageError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Locked(error)
            | Self::Corrupt(error)
            | Self::Full(error)
            | Self::Sqlite(error) => Some(error),
            Self::InvalidJson(error) => Some(error),
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl StorageError {
    /// Extra free space to request when the thread store could not open.
    pub fn additional_space_to_open(&self) -> Option<u64> {
        match self {
            Self::InsufficientSpace { additional_bytes } => Some(*additional_bytes),
            Self::Full(_) => Some(crate::schema::STARTUP_SPACE_MARGIN),
            Self::Io(error) if error.kind() == std::io::ErrorKind::StorageFull => {
                Some(crate::schema::STARTUP_SPACE_MARGIN)
            }
            _ => None,
        }
    }
}

impl From<std::io::Error> for StorageError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<rusqlite::Error> for StorageError {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => Self::Locked(error),
            Some(
                ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase | ErrorCode::SchemaChanged,
            ) => Self::Corrupt(error),
            Some(ErrorCode::DiskFull) => Self::Full(error),
            _ if matches!(
                error,
                rusqlite::Error::IntegralValueOutOfRange(..)
                    | rusqlite::Error::InvalidColumnType(..)
            ) =>
            {
                Self::Corrupt(error)
            }
            _ => Self::Sqlite(error),
        }
    }
}

impl From<serde_json::Error> for StorageError {
    fn from(error: serde_json::Error) -> Self {
        Self::InvalidJson(error)
    }
}

pub(crate) fn sqlite_integer(field: &'static str, value: u64) -> Result<i64, StorageError> {
    i64::try_from(value).map_err(|_| StorageError::IntegerOutOfRange { field, value })
}

pub(crate) fn unsigned_integer(column: usize, value: i64) -> rusqlite::Result<u64> {
    u64::try_from(value).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(column, value))
}
