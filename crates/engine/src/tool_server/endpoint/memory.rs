//! In-memory engines hold a private lock so another engine can sweep abandoned registrations.

use std::fs::{self, File};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use avcode_mcp_bridge::unix_path::open_directory;
use rustix::fs::{FlockOperation, Mode, OFlags, flock, openat};

pub(super) const PREFIX: &str = "am-";
pub(super) const OWNER: &str = "owner.lock";

pub(super) fn claim(directory: &Path) -> io::Result<File> {
    let owner = tempfile::Builder::new()
        .prefix(".owner-")
        .tempfile_in(directory)?;
    flock(owner.as_file(), FlockOperation::NonBlockingLockExclusive)?;
    // A concurrent sweep must see the marker only after its lock is held.
    Ok(owner.persist_noclobber(directory.join(OWNER))?)
}

pub(super) fn sweep(base: &Path) {
    let Ok(entries) = base.read_dir() else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.as_encoded_bytes();
        if let Some(suffix) = name.strip_prefix(PREFIX.as_bytes())
            && suffix.len() == 24
            && suffix.iter().all(u8::is_ascii_hexdigit)
        {
            let _ = sweep_directory(&entry.path());
        }
    }
}

fn sweep_directory(path: &Path) -> io::Result<()> {
    let uid = rustix::process::geteuid().as_raw();
    let directory = File::from(open_directory(path)?);
    if !super::private_owner(&directory.metadata()?, uid) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let owner = File::from(openat(
        directory,
        OWNER,
        OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
        Mode::empty(),
    )?);
    let metadata = owner.metadata()?;
    if !metadata.is_file() || metadata.uid() != uid || metadata.mode() & 0o777 != 0o600 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    flock(&owner, FlockOperation::NonBlockingLockExclusive)?;
    super::remove_stale(path, &path.join(super::SOCKET))?;
    fs::remove_file(path.join(OWNER))?;
    fs::remove_dir(path)
}
