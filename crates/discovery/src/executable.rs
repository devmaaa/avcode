use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The file identity used to deduplicate probes and detect replacements.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExecutableIdentity {
    canonical_path: PathBuf,
    size: u64,
    modified: SystemTime,
    unix_file: (u64, u64, i64, i64),
}

impl ExecutableIdentity {
    pub(crate) fn read(path: &Path) -> Option<Self> {
        let canonical_path = path.canonicalize().ok()?;
        let metadata = canonical_path.metadata().ok()?;
        if !metadata.is_file() {
            return None;
        }
        rustix::fs::access(&canonical_path, rustix::fs::Access::EXEC_OK).ok()?;
        Self::from_metadata(canonical_path, &metadata)
    }

    fn from_metadata(canonical_path: PathBuf, metadata: &Metadata) -> Option<Self> {
        Some(Self {
            canonical_path,
            size: metadata.len(),
            modified: metadata.modified().ok()?,
            unix_file: (
                metadata.dev(),
                metadata.ino(),
                metadata.ctime(),
                metadata.ctime_nsec(),
            ),
        })
    }

    pub(crate) fn canonical_path(&self) -> &Path {
        &self.canonical_path
    }

    pub(crate) fn file_number(&self) -> (u64, u64) {
        (self.unix_file.0, self.unix_file.1)
    }

    /// Stable local stamp for a saved catalogue. Unix change time detects
    /// content replacement even when a modification time is restored.
    pub fn stamp(&self) -> String {
        let (device, inode, changed, nanos) = self.unix_file;
        format!("{device}:{inode}:{}:{changed}:{nanos}", self.size)
    }

    /// Compare the launch path with the file seen before probing.
    pub fn matches(&self, path: &Path) -> bool {
        Self::read(path).as_ref() == Some(self)
    }
}
