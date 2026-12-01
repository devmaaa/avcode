//! Chooses a short local address and removes only the engine's own files.

use std::fs::{self, DirBuilder, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};

use avcode_mcp_bridge::unix_path::open_directory;
use sha2::{Digest, Sha256};

mod memory;

const SOCKET: &str = "mcp.sock";
// Leave room for the trailing NUL in sockaddr_un on macOS and Linux.
const MAX_SOCKET_PATH: usize = 103;

#[derive(Debug)]
pub(crate) struct SocketPath {
    path: PathBuf,
    memory_owner: Option<fs::File>,
}

impl SocketPath {
    pub(super) fn directory(&self) -> PathBuf {
        self.path.with_file_name("")
    }
}

impl Drop for SocketPath {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = remove_registrations(&self.directory());
        if self.memory_owner.is_some() {
            let _ = fs::remove_file(self.directory().join(memory::OWNER));
        }
        let _ = fs::remove_dir(self.directory());
    }
}

/// Disk callers hold the canonical database's owner lock throughout bind.
pub(super) fn bind(
    database: Option<&Path>,
    base: Option<&Path>,
) -> io::Result<(UnixListener, SocketPath)> {
    let base = match base {
        Some(path) => path.to_path_buf(),
        None => system_base()?,
    };
    let directory = directory(database, &base)?;
    let path = directory.join(SOCKET);
    if path.as_os_str().len() > MAX_SOCKET_PATH {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    memory::sweep(&base);
    private_directory(&directory)?;
    let memory_owner = if database.is_some() {
        remove_stale(&directory, &path)?;
        None
    } else {
        Some(memory::claim(&directory)?)
    };
    let listener = UnixListener::bind(&path)?;
    let owned = SocketPath { path, memory_owner };
    fs::set_permissions(&owned.path, Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    Ok((listener, owned))
}

pub(super) fn directory(database: Option<&Path>, base: &Path) -> io::Result<PathBuf> {
    check_parent(base)?;
    check_private(base)?;
    let (prefix, name) = match database {
        Some(database) => (
            "av-",
            format!(
                "{:x}",
                Sha256::digest(database.canonicalize()?.as_os_str().as_encoded_bytes())
            ),
        ),
        None => (memory::PREFIX, uuid::Uuid::new_v4().simple().to_string()),
    };
    Ok(base.join(format!("{prefix}{}", &name[..24])))
}

fn system_base() -> io::Result<PathBuf> {
    if let Some(base) = user_directory() {
        return Ok(base);
    }
    let uid = rustix::process::geteuid().as_raw();
    let base = Path::new("/tmp")
        .canonicalize()?
        .join(format!("avcode-{uid}"));
    check_parent(&base)?;
    private_directory(&base)?;
    Ok(base)
}

#[cfg(target_os = "macos")]
fn user_directory() -> Option<PathBuf> {
    let path = super::macos::user_temp()?;
    // Darwin returns the system's /var alias. Use its physical spelling on the wire.
    Some(path.strip_prefix("/var").map_or_else(
        |_| path.clone(),
        |suffix| Path::new("/private/var").join(suffix),
    ))
}

#[cfg(target_os = "linux")]
fn user_directory() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("XDG_RUNTIME_DIR").filter(|path| !path.is_empty()) {
        return Some(path.into());
    }
    let uid = rustix::process::geteuid().as_raw();
    let path = PathBuf::from(format!("/run/user/{uid}"));
    match path.symlink_metadata() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        _ => Some(path),
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn user_directory() -> Option<PathBuf> {
    None
}

fn private_directory(path: &Path) -> io::Result<()> {
    match DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    check_private(path)
}

fn check_private(path: &Path) -> io::Result<()> {
    let metadata = fs::File::from(open_directory(path)?).metadata()?;
    if !private_owner(&metadata, rustix::process::geteuid().as_raw()) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

fn check_parent(base: &Path) -> io::Result<()> {
    let parent = base.parent().ok_or(io::ErrorKind::PermissionDenied)?;
    let metadata = fs::File::from(open_directory(parent)?).metadata()?;
    if !trusted_parent(
        metadata.uid(),
        metadata.mode(),
        rustix::process::geteuid().as_raw(),
    ) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

pub(super) fn trusted_parent(owner: u32, mode: u32, uid: u32) -> bool {
    (owner == uid || owner == 0) && mode & 0o022 == 0
}

pub(super) fn private_owner(metadata: &fs::Metadata, uid: u32) -> bool {
    metadata.is_dir() && metadata.uid() == uid && metadata.mode() & 0o777 == 0o700
}

fn remove_stale(directory: &Path, socket: &Path) -> io::Result<()> {
    match socket.symlink_metadata() {
        Ok(metadata) if metadata.file_type().is_socket() => fs::remove_file(socket)?,
        Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    remove_registrations(directory)
}

fn remove_registrations(directory: &Path) -> io::Result<()> {
    for entry in directory.read_dir()? {
        let entry = entry?;
        let name = entry.file_name();
        if name.as_encoded_bytes().starts_with(b"registration-")
            || name.as_encoded_bytes().starts_with(b"claude-")
        {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}
