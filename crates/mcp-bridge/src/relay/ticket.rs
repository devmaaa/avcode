//! Reads only a registration in avcode's private socket directory.

use std::ffi::OsString;
use std::fs::{File, Metadata};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;

use rustix::fs::{AtFlags, FileType, FlockOperation, Mode, OFlags, flock, openat, statat};

use crate::unix_path::open_directory;

// Give the engine time to renew after a disconnect, within both handshake limits.
pub(super) const RENEWAL_LIMIT: Duration = Duration::from_secs(4);
const RENEWAL_INTERVAL: Duration = Duration::from_millis(20);

pub(super) struct Ticket {
    directory: File,
    name: OsString,
    uid: u32,
}

pub(super) fn open(path: &Path) -> io::Result<Ticket> {
    let uid = rustix::process::geteuid().as_raw();
    let directory = path.parent().ok_or(io::ErrorKind::PermissionDenied)?;
    let name = path.file_name().ok_or(io::ErrorKind::PermissionDenied)?;
    if !name.as_encoded_bytes().starts_with(b"registration-") {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let parent = directory.parent().ok_or(io::ErrorKind::PermissionDenied)?;
    let base = File::from(open_directory(parent)?).metadata()?;
    if (base.uid() != uid && base.uid() != 0) || base.mode() & 0o022 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let directory = File::from(open_directory(directory)?);
    if !private(&directory.metadata()?, uid, 0o700) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let socket = statat(&directory, "mcp.sock", AtFlags::SYMLINK_NOFOLLOW)?;
    if FileType::from_raw_mode(socket.st_mode) != FileType::Socket
        || socket.st_uid != uid
        || socket.st_mode & 0o777 != 0o600
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(Ticket {
        directory,
        name: name.to_owned(),
        uid,
    })
}

impl Ticket {
    pub(super) async fn read_when_ready(
        &self,
        limit: Duration,
    ) -> io::Result<[u8; super::CAPABILITY_BYTES]> {
        // A harness can restart a bridge before the engine observes its old
        // connection closing. Only a missing registration can be transient.
        tokio::time::timeout(limit, async {
            let mut clock = tokio::time::interval(RENEWAL_INTERVAL);
            clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                clock.tick().await;
                match self.read() {
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    result => return result,
                }
            }
        })
        .await
        .map_err(|_| io::ErrorKind::NotFound)?
    }

    fn read(&self) -> io::Result<[u8; super::CAPABILITY_BYTES]> {
        let fd = openat(
            &self.directory,
            &self.name,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
            Mode::empty(),
        )?;
        let mut file = File::from(fd);
        let metadata = file.metadata()?;
        let mut capability = [0; super::CAPABILITY_BYTES];
        if !metadata.is_file()
            || !private(&metadata, self.uid, 0o600)
            || metadata.len() != capability.len() as u64
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        flock(&file, FlockOperation::NonBlockingLockExclusive)?;
        file.read_exact(&mut capability)?;
        let current = statat(&self.directory, &self.name, AtFlags::SYMLINK_NOFOLLOW)?;
        if (current.st_ino, current.st_dev) != (metadata.ino() as _, metadata.dev() as _) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(capability)
    }
}

fn private(metadata: &Metadata, uid: u32, mode: u32) -> bool {
    metadata.uid() == uid && metadata.mode() & 0o777 == mode
}

#[cfg(test)]
mod tests;
