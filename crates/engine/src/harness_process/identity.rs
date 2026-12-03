//! Reads the kernel identity of a live harness group leader.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub(super) struct ProcessIdentity {
    boot: String,
    start: [u64; 2],
    executable: Vec<u8>,
}

impl ProcessIdentity {
    pub(super) fn read(pid: u32) -> Option<Self> {
        let start = leader_start(pid)?;
        let boot = boot_identity()?;
        let executable = executable(pid)?;
        // A numeric pid can be reused during the read.
        (leader_start(pid) == Some(start)).then_some(Self {
            boot,
            start,
            executable,
        })
    }

    pub(super) fn same_start_as(&self, previous: &Self) -> bool {
        self.boot == previous.boot && self.start == previous.start
    }
}

#[cfg(target_os = "macos")]
use super::macos::{boot_identity, executable, leader_start};

#[cfg(target_os = "linux")]
fn leader_start(pid: u32) -> Option<[u64; 2]> {
    super::detached::group_leader_start(pid).map(|start| [start, 0])
}

#[cfg(target_os = "linux")]
fn boot_identity() -> Option<String> {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .ok()
        .map(|id| id.trim().to_owned())
        .filter(|id| !id.is_empty())
}

#[cfg(target_os = "linux")]
fn executable(pid: u32) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStringExt;
    Some(
        std::fs::read_link(format!("/proc/{pid}/exe"))
            .ok()?
            .into_os_string()
            .into_vec(),
    )
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn leader_start(_pid: u32) -> Option<[u64; 2]> {
    None
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn boot_identity() -> Option<String> {
    None
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn executable(_pid: u32) -> Option<Vec<u8>> {
    None
}
