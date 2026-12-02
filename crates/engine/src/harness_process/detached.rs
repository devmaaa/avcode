//! Best-effort cleanup of Linux descendants that left a harness process group.

use std::collections::HashMap;
#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::os::fd::OwnedFd;
#[cfg(target_os = "linux")]
use std::path::Path;
use std::str;

#[cfg(target_os = "linux")]
use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};

#[cfg(target_os = "linux")]
const PROC: &str = "/proc";
#[cfg(target_os = "linux")]
const MAX_DETACHED: usize = 256;

#[cfg(target_os = "linux")]
#[derive(Default, Debug)]
pub(super) struct Detached(HashMap<u32, OwnedFd>);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Process {
    parent: u32,
    group: u32,
    start: u64,
}

#[cfg(target_os = "linux")]
impl Detached {
    pub(super) fn capture(&mut self, leader: u32) {
        let directory = Path::new(PROC);
        let Ok(entries) = fs::read_dir(directory) else {
            return;
        };
        let snapshot: HashMap<_, _> = entries
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let pid = entry.file_name().to_str()?.parse::<u32>().ok()?;
                Some((pid, read_stat(&entry.path())?))
            })
            .collect();
        for (&pid, entry) in &snapshot {
            if self.0.len() >= MAX_DETACHED {
                break;
            }
            if entry.group == leader || self.0.contains_key(&pid) || pid == leader {
                continue;
            }
            if let Some(handle) = detached_handle(pid, leader, &snapshot, directory) {
                self.0.insert(pid, handle);
            }
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn signal(&self, signal: Signal) {
        for handle in self.0.values() {
            // A pidfd keeps signals bound to the process we verified.
            let _ = pidfd_send_signal(handle, signal);
        }
    }
}

#[cfg(target_os = "linux")]
fn detached_handle(
    pid: u32,
    leader: u32,
    snapshot: &HashMap<u32, Process>,
    directory: &Path,
) -> Option<OwnedFd> {
    let lineage = lineage(pid, leader, snapshot)?;
    let handle = pidfd_open(
        Pid::from_raw(i32::try_from(pid).ok()?)?,
        PidfdFlags::empty(),
    )
    .ok()?;
    // Establish that the ancestry and the process's start time still agree
    // after the handle is opened. The harness leader is held unreaped.
    lineage
        .into_iter()
        .all(|ancestor| {
            read_stat(&directory.join(ancestor.to_string())).as_ref() == snapshot.get(&ancestor)
        })
        .then_some(handle)
}

fn lineage(pid: u32, leader: u32, snapshot: &HashMap<u32, Process>) -> Option<Vec<u32>> {
    let mut chain = Vec::new();
    let mut next = pid;
    for _ in 0..snapshot.len() {
        if next == leader {
            return Some(chain);
        }
        chain.push(next);
        next = snapshot.get(&next)?.parent;
    }
    None
}

#[cfg(target_os = "linux")]
fn read_stat(directory: &Path) -> Option<Process> {
    parse_stat(&fs::read(directory.join("stat")).ok()?)
}

#[cfg(target_os = "linux")]
pub(crate) fn process_parent_and_start(pid: u32) -> Option<(u32, u64)> {
    let info = read_stat(&Path::new(PROC).join(pid.to_string()))?;
    Some((info.parent, info.start))
}

#[cfg(target_os = "linux")]
pub(super) fn group_leader_start(pid: u32) -> Option<u64> {
    let info = read_stat(&Path::new(PROC).join(pid.to_string()))?;
    (pid > 1 && info.group == pid).then_some(info.start)
}

fn parse_stat(stat: &[u8]) -> Option<Process> {
    // comm in field 2 can contain spaces, parentheses and non-UTF-8 bytes.
    let close = stat.iter().rposition(|&byte| byte == b')')?;
    let mut fields = str::from_utf8(&stat[close + 1..])
        .ok()?
        .split_ascii_whitespace();
    let parent = fields.nth(1)?.parse().ok()?;
    let group = fields.next()?.parse().ok()?;
    let start = fields.nth(16)?.parse().ok()?;
    Some(Process {
        parent,
        group,
        start,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_stat_after_names_containing_parentheses_and_spaces() {
        let stat = b"431 (weird ) name) S 421 431 431 0 -1 4194560 98 0 0 0 0 0 0 0 20 0 1 0 8316221 3383296";
        assert_eq!(
            parse_stat(stat),
            Some(Process {
                parent: 421,
                group: 431,
                start: 8316221
            })
        );
    }

    #[test]
    fn selects_only_descendants_of_the_known_leader() {
        let process = |parent| Process {
            parent,
            group: 1,
            start: 0,
        };
        let snapshot = HashMap::from([
            (1, process(0)),
            (2, process(1)),
            (3, process(2)),
            (4, process(3)),
            (5, process(1)),
            (6, process(6)),
        ]);
        assert_eq!(lineage(4, 2, &snapshot), Some(vec![4, 3]));
        assert_eq!(lineage(5, 2, &snapshot), None);
        assert_eq!(lineage(6, 2, &snapshot), None);
    }
}
