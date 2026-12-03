//! Establishes and verifies the selected native launcher without executing it.

use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read as _};
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::{DiagnosticError, Result};

const MAX_BINARY: u64 = 512 * 1024 * 1024;

#[derive(Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Binary {
    pub(super) path: PathBuf,
    pub(super) sha256: String,
    file: Fingerprint,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct Fingerprint {
    device: u64,
    inode: u64,
    owner: u32,
    mode: u32,
    length: u64,
    changed: (i64, i64),
}

impl Binary {
    pub(super) fn read(path: PathBuf) -> Result<Self> {
        let mut file = open(&path)?;
        let before = Fingerprint::read(&file.metadata()?);
        if before.mode & 0o111 == 0 {
            return Err(DiagnosticError::new("Select a file marked executable."));
        }
        if before.length > MAX_BINARY {
            return Err(DiagnosticError::new(
                "The selected executable exceeds 512 MiB.",
            ));
        }
        let mut hasher = Sha256::new();
        let copied = io::copy(&mut (&mut file).take(MAX_BINARY + 1), &mut hasher)?;
        if copied != before.length || before != Fingerprint::read(&file.metadata()?) {
            return Err(changed());
        }
        Ok(Self {
            path,
            sha256: format!("{:x}", hasher.finalize()),
            file: before,
        })
    }

    pub(super) fn check_native(&self) -> Result<()> {
        let mut file = open(&self.path)?;
        let fingerprint = Fingerprint::read(&file.metadata()?);
        if fingerprint != self.file {
            return Err(changed());
        }
        if !matches!(fingerprint.owner, 0)
            && fingerprint.owner != rustix::process::geteuid().as_raw()
        {
            return Err(DiagnosticError::new(
                "The native executable must be owned by this user or root.",
            ));
        }
        if fingerprint.mode & 0o6022 != 0
            || rustix::fs::access(&self.path, rustix::fs::Access::EXEC_OK).is_err()
        {
            return Err(DiagnosticError::new(
                "The executable must be executable, without set-id or group/other write permissions.",
            ));
        }
        let mut header = [0; 20];
        file.read_exact(&mut header).map_err(|_| {
            DiagnosticError::new("The selected launcher is not a supported native executable.")
        })?;
        if !native_header(&header) {
            return Err(DiagnosticError::new(
                "Select the native Codex binary for this machine. Script and package-manager shims are refused.",
            ));
        }
        Ok(())
    }
}

pub(super) fn changed() -> DiagnosticError {
    DiagnosticError::new(
        "The selected Codex executable changed. Start a fresh diagnostic with the verified binary.",
    )
}

fn open(path: &Path) -> Result<File> {
    Ok(OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)
        .and_then(|file| {
            if file.metadata()?.is_file() {
                Ok(file)
            } else {
                Err(io::ErrorKind::InvalidInput.into())
            }
        })?)
}

impl Fingerprint {
    fn read(metadata: &Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            owner: metadata.uid(),
            mode: metadata.mode(),
            length: metadata.len(),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        }
    }
}

fn native_header(header: &[u8; 20]) -> bool {
    let arm = cfg!(target_arch = "aarch64");
    let intel = cfg!(target_arch = "x86_64");
    if cfg!(target_os = "macos") {
        header[..4] == [0xcf, 0xfa, 0xed, 0xfe]
            && header[4..8] == [if arm { 12 } else { 7 }, 0, 0, 1]
            && header[12..16] == [2, 0, 0, 0] // MH_EXECUTE
            && (arm || intel)
    } else if cfg!(target_os = "linux") {
        header[..6] == *b"\x7fELF\x02\x01"
            && matches!(header[16..18], [2 | 3, 0]) // ET_EXEC or PIE
            && header[18..20] == [if arm { 183 } else { 62 }, 0]
            && (arm || intel)
    } else {
        false
    }
}
