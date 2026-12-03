//! Classifies storage startup failures for the app and owns the process lock.

use std::fmt;
use std::fs::TryLockError;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use avcode_storage::StorageError;
use tokio::sync::oneshot;

mod owner_lock;
use owner_lock::OwnerLock;

/// Keeps the engine's owner lock held while another local database is open.
#[derive(Debug, Clone)]
pub struct DataFolderLease {
    _lock: Arc<OwnerLock>,
}

/// A single progress notification while the engine is opening its thread store.
#[derive(Debug)]
pub struct StorageUpgradeNotice(oneshot::Sender<Option<PathBuf>>);

impl StorageUpgradeNotice {
    /// The notified path names the previous-schema copy, when saving one.
    pub fn channel() -> (Self, oneshot::Receiver<Option<PathBuf>>) {
        let (sender, receiver) = oneshot::channel();
        (Self(sender), receiver)
    }

    pub(super) fn send(self, copy: Option<&Path>) {
        let _ = self.0.send(copy.map(Path::to_owned));
    }
}

/// Why the engine could not open its database.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DatabaseOpenFailure {
    AlreadyRunning,
    Locked,
    NewerSchema { found: i32, supported: i32 },
    Damaged,
    DiskFull { additional_bytes: u64 },
    UpgradeCopyConflict,
    LocationUnavailable,
}

/// Contained in the `io::Error` returned by `avcode_engine::start` when
/// opening the database fails. Use `io::Error::get_ref` to downcast it.
#[derive(Debug)]
pub struct DatabaseOpenError {
    pub kind: DatabaseOpenFailure,
    pub path: PathBuf,
    cause: Box<dyn std::error::Error + Send + Sync>,
}

impl DatabaseOpenError {
    fn new(
        path: &Path,
        kind: DatabaseOpenFailure,
        cause: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        Self {
            kind,
            path: path.to_owned(),
            cause: Box::new(cause),
        }
    }

    pub(super) fn storage(path: &Path, cause: StorageError) -> Self {
        if let Some(additional_bytes) = cause.additional_space_to_open() {
            return Self::new(
                path,
                DatabaseOpenFailure::DiskFull { additional_bytes },
                cause,
            );
        }
        let kind = match cause {
            StorageError::UpgradeCopyConflict(_) => DatabaseOpenFailure::UpgradeCopyConflict,
            StorageError::Locked(_) => DatabaseOpenFailure::Locked,
            StorageError::NewerSchema { found, supported } => {
                DatabaseOpenFailure::NewerSchema { found, supported }
            }
            StorageError::Corrupt(_)
            | StorageError::IntegrityCheck
            | StorageError::WrongDatabase
            | StorageError::InvalidJson(_) => DatabaseOpenFailure::Damaged,
            _ => DatabaseOpenFailure::LocationUnavailable,
        };
        Self::new(path, kind, cause)
    }
}

impl fmt::Display for DatabaseOpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.kind == DatabaseOpenFailure::AlreadyRunning {
            f.write_str("avcode is already running with this data")
        } else {
            self.cause.fmt(f)
        }
    }
}

impl std::error::Error for DatabaseOpenError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&*self.cause)
    }
}

pub(super) fn lock_database(path: &Path) -> Result<(PathBuf, DataFolderLease), DatabaseOpenError> {
    let unavailable = |error| DatabaseOpenError::storage(path, StorageError::Io(error));
    let path = canonical_database_path(path).map_err(unavailable)?;
    let mut lock_path = path.as_os_str().to_owned();
    lock_path.push(".lock");
    match OwnerLock::acquire(lock_path.into()) {
        Ok(lock) => Ok((
            path,
            DataFolderLease {
                _lock: Arc::new(lock),
            },
        )),
        Err(TryLockError::WouldBlock) => Err(DatabaseOpenError::new(
            &path,
            DatabaseOpenFailure::AlreadyRunning,
            TryLockError::WouldBlock,
        )),
        Err(TryLockError::Error(error)) => Err(unavailable(error)),
    }
}

fn canonical_database_path(path: &Path) -> io::Result<PathBuf> {
    match path.canonicalize() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            // A dangling symlink has its own sidecar path but would create the
            // database at the target. Wait for the target to exist first.
            if path.symlink_metadata().is_ok() {
                return Err(error);
            }
            let Some(name) = path.file_name() else {
                return Err(error);
            };
            let parent = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            Ok(parent.canonicalize()?.join(name))
        }
        Ok(path) => {
            #[cfg(unix)]
            check_link_count(&path)?;
            Ok(path)
        }
        Err(error) => Err(error),
    }
}

#[cfg(unix)]
fn check_link_count(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;

    let metadata = path.metadata()?;
    if metadata.is_file() && metadata.nlink() > 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "hard-linked databases cannot share the same SQLite journal",
        ));
    }
    Ok(())
}

#[cfg(all(test, unix))]
#[test]
fn a_child_retaining_the_descriptor_cannot_delay_reopening() {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let (_, lock) = lock_database(&path).unwrap();
    // Pass the same open file description to a gated child. This is the
    // descriptor a forked child can retain until close-on-exec runs.
    assert!(lock._lock.closes_on_exec());
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", "printf 'ready\\n'; kill -STOP $$"])
        .stdin(Stdio::from(lock._lock.duplicate().unwrap()))
        .stdout(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let mut ready = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    drop(lock);
    let reopened = crate::start(crate::EngineConfig::default().database_path(path));
    let killed = child.kill();
    child.wait().unwrap();

    assert_eq!(ready, "ready\n");
    killed.unwrap();
    assert!(reopened.is_ok(), "{reopened:?}");
}

#[cfg(test)]
#[test]
fn disk_full_keeps_the_required_space_at_the_startup_boundary() {
    let path = Path::new("threads.sqlite");
    for cause in [
        StorageError::InsufficientSpace {
            additional_bytes: 123_456,
        },
        StorageError::Io(io::ErrorKind::StorageFull.into()),
        StorageError::from(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_FULL),
            None,
        )),
    ] {
        let additional_bytes = cause.additional_space_to_open().unwrap();
        let error = DatabaseOpenError::storage(path, cause);
        assert_eq!(
            error.kind,
            DatabaseOpenFailure::DiskFull { additional_bytes }
        );
        assert_eq!(error.path, path);
    }
}
