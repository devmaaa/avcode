//! The local process records tied to the database's owner lock.

use std::fs::File;
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};

use avcode_events::ThreadId;
use serde::{Deserialize, Serialize};

use super::identity::ProcessIdentity;

const VERSION: u8 = 1;
const MAX_BYTES: u64 = 1024 * 1024;

#[derive(Debug)]
pub(crate) struct ProcessJournal {
    path: PathBuf,
    records: Vec<ProcessRecord>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct ProcessRecord {
    pub(crate) thread: ThreadId,
    pub(super) pid: u32,
    pub(super) identity: ProcessIdentity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum RestartRecovery {
    Stopped,
    Unverified,
    StopFailed,
}

#[derive(Deserialize, Serialize)]
struct Saved<T> {
    version: u8,
    records: T,
}

impl ProcessJournal {
    pub(crate) fn open(database: &Path) -> io::Result<Self> {
        let mut path = database.as_os_str().to_owned();
        path.push(".processes");
        let path = PathBuf::from(path);
        let records = match open_private(&path) {
            Ok(file) => read_records(file)?,
            Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error),
        };
        Ok(Self { path, records })
    }

    pub(crate) fn stop_for(&self, thread: &ThreadId) -> Option<RestartRecovery> {
        self.records
            .iter()
            .filter(|process| &process.thread == thread)
            .map(ProcessRecord::stop_if_verified)
            .max()
    }

    pub(crate) fn clear(&mut self) -> io::Result<()> {
        if self.records.is_empty() {
            return Ok(());
        }
        self.save(Vec::new())
    }

    pub(super) fn insert(&mut self, record: ProcessRecord) -> io::Result<()> {
        let mut records = self.records.clone();
        records.retain(|prior| prior.pid != record.pid);
        records.push(record);
        self.save(records)
    }

    pub(super) fn remove(&mut self, pid: u32) -> io::Result<()> {
        let mut records = self.records.clone();
        records.retain(|record| record.pid != pid);
        if records.len() == self.records.len() {
            return Ok(());
        }
        self.save(records)
    }

    pub(super) fn refresh_executable(&mut self, pid: u32) -> io::Result<()> {
        let Some(mut record) = self
            .records
            .iter()
            .find(|record| record.pid == pid)
            .cloned()
        else {
            return Ok(());
        };
        let Some(identity) = ProcessIdentity::read(pid) else {
            return Ok(());
        };
        if identity != record.identity && identity.same_start_as(&record.identity) {
            record.identity = identity;
            self.insert(record)?;
        }
        Ok(())
    }

    fn save(&mut self, records: Vec<ProcessRecord>) -> io::Result<()> {
        let parent = self
            .path
            .parent()
            .ok_or_else(|| io::Error::other("process journal has no parent"))?;
        let mut pending = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(
            &mut pending,
            &Saved {
                version: VERSION,
                records: &records,
            },
        )?;
        if pending.as_file().metadata()?.len() > MAX_BYTES {
            return Err(invalid_records());
        }
        pending.as_file().sync_all()?;
        pending.persist(&self.path)?;
        self.records = records;
        File::open(parent)?.sync_all()
    }
}

fn read_records(file: File) -> io::Result<Vec<ProcessRecord>> {
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(invalid_records());
    }
    let saved: Saved<Vec<ProcessRecord>> = serde_json::from_slice(&bytes)?;
    if saved.version != VERSION {
        return Err(invalid_records());
    }
    Ok(saved.records)
}

fn invalid_records() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "unreadable harness process records")
}

#[cfg(unix)]
fn open_private(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let file = File::options()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file()
        || metadata.mode() & 0o077 != 0
        || metadata.nlink() != 1
        || metadata.uid() != rustix::process::geteuid().as_raw()
    {
        return Err(invalid_records());
    }
    Ok(file)
}

#[cfg(not(unix))]
fn open_private(path: &Path) -> io::Result<File> {
    File::open(path)
}

impl ProcessRecord {
    #[cfg(unix)]
    fn stop_if_verified(&self) -> RestartRecovery {
        use rustix::process::{Pid, Signal, kill_process_group};

        let Some(group) = i32::try_from(self.pid).ok().and_then(Pid::from_raw) else {
            return RestartRecovery::Unverified;
        };
        if ProcessIdentity::read(self.pid).as_ref() != Some(&self.identity) {
            return RestartRecovery::Unverified;
        }
        // This leader is no longer our child, so we cannot pin it unreaped
        // across a grace period. Make one group signal after verification.
        match kill_process_group(group, Signal::KILL) {
            Ok(()) => self.wait_until_stopped(),
            Err(error) => {
                log::warn!("a verified harness process group could not be stopped: {error}");
                RestartRecovery::StopFailed
            }
        }
    }

    #[cfg(not(unix))]
    fn stop_if_verified(&self) -> RestartRecovery {
        RestartRecovery::Unverified
    }

    #[cfg(unix)]
    fn wait_until_stopped(&self) -> RestartRecovery {
        for _ in 0..50 {
            if ProcessIdentity::read(self.pid).as_ref() != Some(&self.identity) {
                return RestartRecovery::Stopped;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        RestartRecovery::StopFailed
    }
}
