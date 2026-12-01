//! Observe exit before reaping the leader, which pins the process group ID.

use std::io;
use std::time::Duration;

const POLL: Duration = Duration::from_millis(20);

pub(super) async fn wait_for_exit(pid: u32) -> io::Result<()> {
    while !has_exited(pid)? {
        tokio::time::sleep(POLL).await;
    }
    Ok(())
}

#[cfg(unix)]
pub(super) fn has_exited(pid: u32) -> io::Result<bool> {
    use rustix::io::Errno;
    use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};

    let pid = i32::try_from(pid)
        .ok()
        .and_then(Pid::from_raw)
        .ok_or_else(|| io::Error::other("invalid harness process id"))?;
    let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    match waitid(WaitId::Pid(pid), options) {
        Ok(status) => Ok(status.is_some()),
        Err(Errno::INTR) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

#[cfg(not(unix))]
pub(super) fn has_exited(_pid: u32) -> io::Result<bool> {
    Err(io::ErrorKind::Unsupported.into())
}
