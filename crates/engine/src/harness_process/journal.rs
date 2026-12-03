//! The local process records tied to the database's owner lock.

use std::fs::File;
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::time::{Duration, Instant};

use avcode_events::ThreadId;
use serde::{Deserialize, Serialize};

use super::identity::ProcessIdentity;

const VERSION: u8 = 1;
const MAX_BYTES: u64 = 1024 * 1024;
#[cfg(unix)]
const STOP_WAIT: Duration = Duration::from_millis(500);
#[cfg(unix)]
const POLL: Duration = Duration::from_millis(10);

#[derive(Debug)]
pub(crate) struct ProcessJournal {
    path: PathBuf,
    records: Vec<ProcessRecord>,
    unreadable: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct ProcessRecord {
    pub(crate) thread: ThreadId,
    pub(super) pid: u32,
    pub(super) identity: ProcessIdentity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum RestartRecovery {
    AlreadyGone,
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
    pub(crate) fn open(database: &Path) -> Self {
        let mut path = database.as_os_str().to_owned();
        path.push(".processes");
        let path = PathBuf::from(path);
        let (records, unreadable) = match open_private(&path).and_then(read_records) {
            Ok(records) => (records, false),
            Err(error) if error.kind() == ErrorKind::NotFound => (Vec::new(), false),
            Err(error) => {
                log::warn!("could not read the process journal: {error}");
                (Vec::new(), true)
            }
        };
        Self {
            path,
            records,
            unreadable,
        }
    }

    pub(crate) fn unreadable(&self) -> bool {
        self.unreadable
    }

    pub(crate) fn stop_for(&self, thread: &ThreadId) -> Option<RestartRecovery> {
        if self.unreadable {
            return Some(RestartRecovery::Unverified);
        }
        self.records
            .iter()
            .filter(|process| &process.thread == thread)
            .map(ProcessRecord::stop_if_verified)
            .max()
    }

    pub(crate) fn clear(&mut self) {
        let result = if std::mem::take(&mut self.unreadable) {
            let mut aside = self.path.as_os_str().to_owned();
            aside.push(".unreadable");
            std::fs::rename(&self.path, aside)
                .inspect(|()| log::info!("set aside the unreadable process journal"))
        } else if std::mem::take(&mut self.records).is_empty() {
            return;
        } else {
            self.save(Vec::new())
        };
        if let Err(error) = result {
            log::warn!("could not clear the process journal after restart: {error}");
        }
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
    let saved: Saved<Vec<ProcessRecord>> =
        serde_json::from_slice(&bytes).map_err(|_| invalid_records())?;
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
        use rustix::process::{Pid, Signal};

        let Some(group) = i32::try_from(self.pid).ok().and_then(Pid::from_raw) else {
            return RestartRecovery::Unverified;
        };
        let started = Instant::now();
        if ProcessIdentity::read(self.pid).as_ref() != Some(&self.identity) {
            return if super::groups::group_exists(self.pid) {
                RestartRecovery::Unverified
            } else {
                RestartRecovery::AlreadyGone
            };
        }
        if !signal(group, Signal::TERM) {
            return if super::groups::group_exists(self.pid) {
                RestartRecovery::StopFailed
            } else {
                RestartRecovery::AlreadyGone
            };
        }
        if self.wait_for_empty_group(started + super::groups::TERM_GRACE) {
            return RestartRecovery::Stopped;
        }
        // This leader is no longer our child. Verify it again before escalation.
        if ProcessIdentity::read(self.pid).as_ref() != Some(&self.identity)
            || !signal(group, Signal::KILL)
        {
            return self.stopped_or_failed();
        }
        if self.wait_for_empty_group(started + STOP_WAIT) {
            RestartRecovery::Stopped
        } else {
            RestartRecovery::StopFailed
        }
    }

    #[cfg(not(unix))]
    fn stop_if_verified(&self) -> RestartRecovery {
        RestartRecovery::Unverified
    }

    #[cfg(unix)]
    fn wait_for_empty_group(&self, deadline: Instant) -> bool {
        while super::groups::group_exists(self.pid) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            std::thread::sleep(POLL.min(remaining));
        }
        true
    }

    #[cfg(unix)]
    fn stopped_or_failed(&self) -> RestartRecovery {
        if super::groups::group_exists(self.pid) {
            RestartRecovery::StopFailed
        } else {
            RestartRecovery::Stopped
        }
    }
}

#[cfg(unix)]
fn signal(group: rustix::process::Pid, signal: rustix::process::Signal) -> bool {
    match rustix::process::kill_process_group(group, signal) {
        Ok(()) => true,
        Err(rustix::io::Errno::SRCH) => false,
        Err(error) => {
            log::warn!("a verified harness process group could not be signalled: {error}");
            false
        }
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
#[test]
fn restart_gives_the_verified_leader_a_chance_to_handle_term() {
    use std::io::{BufRead, BufReader};
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("term");
    let mut child = Command::new("/bin/sh")
        .args([
            "-c",
            r#"trap 'echo stopped > "$1"; exit 0' TERM; echo ready; IFS= read -r line"#,
            "replay",
        ])
        .arg(&marker)
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ready = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    assert_eq!(ready, "ready\n");
    let pid = child.id();
    let record = ProcessRecord {
        thread: ThreadId::new("thread"),
        pid,
        identity: ProcessIdentity::read(pid).unwrap(),
    };
    // Keep the shell in its interruptible read while the reaper waits.
    let input = child.stdin.take().unwrap();
    let reap = std::thread::spawn(move || child.wait().unwrap());
    assert_eq!(record.stop_if_verified(), RestartRecovery::Stopped);
    drop(input);
    let success = reap.join().unwrap().success();
    assert!(
        marker.exists(),
        "the group was killed before receiving TERM"
    );
    assert!(success);
}
