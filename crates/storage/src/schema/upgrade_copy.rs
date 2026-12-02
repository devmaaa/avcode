//! Preserve the previous thread store before a one-way upgrade.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

use super::{STARTUP_SPACE_MARGIN, check_integrity, compaction, version};
use crate::StorageError;

pub(super) struct UpgradeCopy<'a> {
    source: &'a Path,
    saved: PathBuf,
    temporary: PathBuf,
    existing: bool,
}

impl<'a> UpgradeCopy<'a> {
    pub(super) fn prepare(source: &'a Path, connection: &Connection) -> Result<Self, StorageError> {
        let saved = saved_path(source);
        let temporary = sidecar(source, ".before-upgrade.tmp");
        clear_temporary(&temporary)?;
        let existing = regular_file_exists(&saved)?;
        let bytes = compaction::database_bytes(connection)?;
        let copies = if existing { 1 } else { 2 };
        let required = bytes
            .saturating_mul(copies)
            .saturating_add(STARTUP_SPACE_MARGIN);
        let available = compaction::available_bytes(source)?;
        #[cfg(test)]
        let available = std::env::var("AVCODE_TEST_UPGRADE_AVAILABLE")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(available);
        check_space(required, available)?;
        Ok(Self {
            source,
            saved,
            temporary,
            existing,
        })
    }

    pub(super) fn path(&self) -> &Path {
        &self.saved
    }

    /// The caller has drained WAL and holds the SQLite write lock.
    pub(super) fn save(&self, connection: &Connection, old: i32) -> Result<(), StorageError> {
        if self.existing {
            return self.reuse(connection, old);
        }
        let result = self.publish(connection, old);
        if result.is_err()
            && let Err(error) = clear_temporary(&self.temporary)
        {
            log::warn!("could not remove the unfinished thread store copy: {error}");
        }
        result
    }

    fn reuse(&self, source: &Connection, old: i32) -> Result<(), StorageError> {
        let matches = (|| {
            let copy = open_snapshot(&self.saved)?;
            check_copy(source, &copy, old)?;
            Ok::<_, StorageError>(super::copy_contents::same(source, &copy)?)
        })();
        if !matches!(matches, Ok(true)) {
            return Err(StorageError::UpgradeCopyConflict(self.saved.clone()));
        }
        sync_parent(&self.saved)?;
        log::info!("Previous thread store kept at {}", self.saved.display());
        Ok(())
    }

    fn publish(&self, connection: &Connection, old: i32) -> Result<(), StorageError> {
        #[cfg(test)]
        super::upgrade_tests::interrupt_copy("before-copy")?;
        if !clone_main(self.source, &self.temporary)? {
            let mut output = OpenOptions::new();
            output.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt as _;
                output.mode(0o600);
            }
            drop(output.open(&self.temporary)?);
            #[cfg(test)]
            super::upgrade_tests::interrupt_copy("copy-file-created")?;
            let source = Connection::open_with_flags(
                self.source,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
            )?;
            source.execute("VACUUM INTO ?1", [sqlite_path(&self.temporary)])?;
        }
        #[cfg(test)]
        super::upgrade_tests::interrupt_copy("copy-written")?;
        sync_file(&self.temporary)?;
        #[cfg(test)]
        super::upgrade_tests::interrupt_copy("copy-synced")?;
        let copy = open_snapshot(&self.temporary)?;
        check_copy(connection, &copy, old)?;
        drop(copy);
        #[cfg(test)]
        super::upgrade_tests::interrupt_copy("copy-checked")?;
        publish_exclusively(&self.temporary, &self.saved).map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                StorageError::UpgradeCopyConflict(self.saved.clone())
            } else {
                error.into()
            }
        })?;
        #[cfg(test)]
        super::upgrade_tests::interrupt_copy("copy-renamed")?;
        sync_parent(&self.saved)?;
        #[cfg(target_os = "macos")]
        rustix::fs::fcntl_fullfsync(File::open(&self.saved)?).map_err(io::Error::from)?;
        #[cfg(test)]
        super::upgrade_tests::interrupt_copy("directory-synced")?;
        log::info!("Previous thread store saved at {}", self.saved.display());
        Ok(())
    }
}

fn check_space(required: u64, available: u64) -> Result<(), StorageError> {
    match required.saturating_sub(available) {
        0 => Ok(()),
        additional_bytes => Err(StorageError::InsufficientSpace { additional_bytes }),
    }
}

fn check_copy(source: &Connection, copy: &Connection, old: i32) -> Result<(), StorageError> {
    check_integrity(copy)?;
    if version(copy)? != old
        || super::copy_contents::counts(source)? != super::copy_contents::counts(copy)?
    {
        return Err(StorageError::IntegrityCheck);
    }
    Ok(())
}

pub(super) fn copy_is_present(source: &Path) -> bool {
    saved_path(source).symlink_metadata().is_ok()
}

/// Successful current-schema opens may retire the previous generation.
pub(super) fn retire(source: &Path) {
    let saved = saved_path(source);
    if let Err(error) = retire_copy(&saved) {
        log::warn!(
            "could not retire the previous thread store at {}: {error}",
            saved.display()
        );
    }
}

fn retire_copy(saved: &Path) -> Result<(), StorageError> {
    if regular_file_exists(saved)? {
        // Only ever remove a checked previous-schema store.
        let copy = open_snapshot(saved)?;
        let old = version(&copy)?;
        if !(1..super::COMPACT_VERSION).contains(&old) {
            return Err(StorageError::UpgradeCopyConflict(saved.to_owned()));
        }
        check_integrity(&copy)?;
        drop(copy);
        fs::remove_file(saved)?;
        sync_parent(saved)?;
    }
    Ok(())
}

fn regular_file_exists(path: &Path) -> Result<bool, StorageError> {
    match path.symlink_metadata() {
        Ok(metadata) if metadata.is_file() => Ok(true),
        Ok(_) => Err(StorageError::UpgradeCopyConflict(path.to_owned())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn clear_temporary(path: &Path) -> io::Result<()> {
    remove_if_present(path)?;
    // An interrupted VACUUM INTO can leave a SQLite rollback journal.
    remove_if_present(&sidecar(path, "-journal"))
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn open_snapshot(path: &Path) -> rusqlite::Result<Connection> {
    let uri = format!("{}?immutable=1", sqlite_path(path));
    Connection::open_with_flags(
        uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
}

// Paths passed to SQLite as URIs preserve non-UTF-8 names on Unix as well.
fn sqlite_path(path: &Path) -> String {
    use std::fmt::Write as _;
    let mut uri = String::from("file:");
    for &byte in path.as_os_str().as_encoded_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'-' | b'_') {
            uri.push(char::from(byte));
        } else {
            let _ = write!(uri, "%{byte:02X}");
        }
    }
    uri
}

fn saved_path(path: &Path) -> PathBuf {
    sidecar(path, ".before-upgrade")
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

fn sync_file(path: &Path) -> io::Result<()> {
    let file = File::open(path)?;
    file.sync_all()?;
    #[cfg(target_os = "macos")]
    rustix::fs::fcntl_fullfsync(&file)?;
    Ok(())
}

fn sync_parent(path: &Path) -> io::Result<()> {
    let directory = path.parent().filter(|path| !path.as_os_str().is_empty());
    File::open(directory.unwrap_or_else(|| Path::new(".")))?.sync_all()
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn publish_exclusively(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE).map_err(Into::into)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn publish_exclusively(from: &Path, to: &Path) -> io::Result<()> {
    fs::hard_link(from, to)?;
    fs::remove_file(from)
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn clone_main(source: &Path, temporary: &Path) -> io::Result<bool> {
    use std::ffi::CString;

    #[cfg(test)]
    if std::env::var_os("AVCODE_TEST_UPGRADE_VACUUM").is_some() {
        return Ok(false);
    }
    let source = CString::new(source.as_os_str().as_encoded_bytes())?;
    let temporary = CString::new(temporary.as_os_str().as_encoded_bytes())?;
    // SAFETY: Both arguments own their NUL-terminated path for the duration of the call.
    if unsafe { libc::clonefile(source.as_ptr(), temporary.as_ptr(), 0) } == 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::ENOTSUP | libc::EXDEV | libc::ENOSYS) => Ok(false),
        _ => Err(error),
    }
}

#[cfg(not(target_os = "macos"))]
fn clone_main(_source: &Path, _temporary: &Path) -> io::Result<bool> {
    Ok(false)
}
