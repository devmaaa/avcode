//! A database owner is exclusive both within this process and across processes.

use std::collections::HashSet;
use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};

static HELD: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);

#[derive(Debug)]
pub(in crate::thread_store) struct OwnerLock {
    path: PathBuf,
    file: Option<File>,
}

impl OwnerLock {
    pub(super) fn acquire(path: PathBuf) -> Result<Self, TryLockError> {
        let mut held = held_paths();
        if held.contains(&path) {
            return Err(TryLockError::WouldBlock);
        }
        let file = open(&path).map_err(TryLockError::Error)?;
        try_lock(&file)?;
        held.insert(path.clone());
        Ok(Self {
            path,
            file: Some(file),
        })
    }
}

impl Drop for OwnerLock {
    fn drop(&mut self) {
        let mut held = held_paths();
        drop(self.file.take());
        held.remove(&self.path);
    }
}

fn held_paths() -> MutexGuard<'static, HashSet<PathBuf>> {
    HELD.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn open(path: &Path) -> io::Result<File> {
    // The sidecar has a single name. On Unix, closing any descriptor for a
    // process-locked inode would release its lock, even a descriptor opened
    // under an alias to check whether the database is already owned.
    #[cfg(unix)]
    match path.symlink_metadata() {
        Ok(metadata) => {
            use std::os::unix::fs::MetadataExt;
            if !metadata.is_file() || metadata.nlink() > 1 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "the database lock must be a regular file with one link",
                ));
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
}

#[cfg(unix)]
fn try_lock(file: &File) -> Result<(), TryLockError> {
    use rustix::fs::{FlockOperation, fcntl_lock};
    use rustix::io::Errno;

    // A process-associated lock is never inherited across fork and the
    // kernel releases it upon close or process exit, even before child exec.
    match fcntl_lock(file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(()),
        Err(Errno::ACCESS | Errno::AGAIN) => Err(TryLockError::WouldBlock),
        Err(error) => Err(TryLockError::Error(error.into())),
    }
}

#[cfg(not(unix))]
fn try_lock(file: &File) -> Result<(), TryLockError> {
    file.try_lock()
}

#[cfg(all(test, unix))]
impl OwnerLock {
    pub(super) fn duplicate(&self) -> io::Result<File> {
        self.file
            .as_ref()
            .ok_or_else(|| io::Error::other("lock has no descriptor"))?
            .try_clone()
    }

    pub(super) fn closes_on_exec(&self) -> bool {
        use rustix::io::{FdFlags, fcntl_getfd};

        self.file
            .as_ref()
            .and_then(|file| fcntl_getfd(file).ok())
            .is_some_and(|flags| flags.contains(FdFlags::CLOEXEC))
    }
}
