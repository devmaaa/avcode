//! Observes descendants using Darwin's local process table.

#![allow(unsafe_code)]

use std::collections::HashMap;
use std::mem::{MaybeUninit, size_of, size_of_val};

use rustix::io::Errno;
use rustix::process::{Pid, Signal, kill_process};

const MAX_RETAINED: usize = 256;
const MAX_SCAN: usize = 4096;
const STOP_SCAN: usize = MAX_SCAN * 2;
const MAX_CHILDREN: usize = 64 * 1024;

#[derive(Debug, Default)]
pub(super) struct Detached {
    retained: HashMap<u32, Start>,
    in_group: HashMap<u32, Start>,
    branches: Vec<Branch>,
    roots: Vec<(u32, Start)>,
}

#[derive(Debug)]
struct Branch {
    pid: u32,
    start: Start,
    children: Vec<u32>,
}

impl Branch {
    fn new(pid: u32, start: Start, children: Vec<u32>) -> Option<Self> {
        (!children.is_empty()).then_some(Self {
            pid,
            start,
            children,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Start(u64, u64);

#[derive(Clone, Copy)]
struct Process {
    parent: u32,
    group: u32,
    start: Start,
}

impl Detached {
    pub(super) fn capture(&mut self, leader: u32) {
        self.observe(leader, process, children, MAX_SCAN);
    }

    /// Stop takes a larger sample, continuing where regular polling left
    /// the scan: starting over would walk the same wide prefix again and
    /// never reach what lies past it.
    pub(super) fn capture_for_stop(&mut self, leader: u32) {
        self.observe_for_stop(leader, process, children);
    }

    fn observe_for_stop(
        &mut self,
        leader: u32,
        lookup: impl Fn(u32) -> Option<Process>,
        child_pids: impl Fn(u32) -> Vec<u32>,
    ) {
        self.observe(leader, lookup, child_pids, STOP_SCAN);
    }

    fn observe(
        &mut self,
        leader: u32,
        lookup: impl Fn(u32) -> Option<Process>,
        child_pids: impl Fn(u32) -> Vec<u32>,
        budget: usize,
    ) {
        self.refresh_retained(leader, &lookup);
        if self.branches.is_empty() && self.roots.is_empty() {
            self.roots
                .extend(self.retained.iter().map(|(&pid, &start)| (pid, start)));
            if let Some(root) = lookup(leader) {
                self.roots.push((leader, root.start));
            }
        }
        self.scan(leader, lookup, child_pids, budget);
    }

    fn refresh_retained(&mut self, leader: u32, lookup: &impl Fn(u32) -> Option<Process>) {
        self.retained
            .retain(|&pid, start| lookup(pid).is_some_and(|info| info.start == *start));
        let mut relocated = Vec::new();
        self.in_group.retain(|&pid, &mut start| {
            let Some(info) = lookup(pid).filter(|info| info.start == start) else {
                return false;
            };
            if info.group == leader {
                return true;
            }
            relocated.push((pid, start));
            false
        });
        for (pid, start) in relocated {
            self.retain(pid, start);
        }
    }

    fn scan(
        &mut self,
        leader: u32,
        lookup: impl Fn(u32) -> Option<Process>,
        child_pids: impl Fn(u32) -> Vec<u32>,
        budget: usize,
    ) {
        // Visit descendants before moving to the next sibling. If the sample
        // fills, retain the unvisited siblings and recheck identities on resume.
        for _ in 0..budget {
            let Some(branch) = self.branches.last_mut() else {
                let Some((pid, start)) = self.roots.pop() else {
                    return;
                };
                if lookup(pid).is_some_and(|info| info.start == start) {
                    self.branches
                        .extend(Branch::new(pid, start, child_pids(pid)));
                }
                continue;
            };
            let Some(pid) = branch.children.pop() else {
                self.branches.pop();
                continue;
            };
            if let Some(child) = lookup(pid)
                && child.parent == branch.pid
                && lookup(branch.pid).is_some_and(|info| info.start == branch.start)
            {
                if child.group != leader {
                    self.retain(pid, child.start);
                } else if self.in_group.len() < MAX_RETAINED {
                    self.in_group.entry(pid).or_insert(child.start);
                }
                self.branches
                    .extend(Branch::new(pid, child.start, child_pids(pid)));
            }
        }
        log::debug!("bounded a harness descendant scan");
    }

    fn retain(&mut self, pid: u32, start: Start) {
        if self.retained.len() < MAX_RETAINED || self.retained.contains_key(&pid) {
            self.retained.insert(pid, start);
        } else {
            log::warn!("could not retain every verified detached harness process");
        }
    }

    pub(super) fn is_empty(&self, leader: u32) -> bool {
        !self
            .retained
            .iter()
            .any(|(&pid, &start)| detached(pid, start, leader))
    }

    pub(super) fn signal(&self, leader: u32, signal: Signal) {
        self.signal_with(leader, signal, process, kill_process);
    }

    fn signal_with(
        &self,
        leader: u32,
        signal: Signal,
        lookup: impl Fn(u32) -> Option<Process>,
        send: impl Fn(Pid, Signal) -> Result<(), Errno>,
    ) {
        for (&pid, &start) in &self.retained {
            if lookup(pid).is_some_and(|info| same_detached_process(info, start, leader))
                && let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw)
                && let Err(error) = send(pid, signal)
                && error != Errno::SRCH
            {
                log::warn!("a detached harness process could not be stopped: {error}");
            }
        }
    }
}

fn detached(pid: u32, start: Start, leader: u32) -> bool {
    process(pid).is_some_and(|info| same_detached_process(info, start, leader))
}

fn same_detached_process(info: Process, start: Start, leader: u32) -> bool {
    info.start == start && info.group != leader
}

fn children(parent: u32) -> Vec<u32> {
    let mut pids = vec![0_i32; 64];
    loop {
        let bytes = size_of_val(pids.as_slice()) as i32;
        // SAFETY: the buffer accepts at most bytes, and proc_listchildpids is read-only.
        let count =
            unsafe { libc::proc_listchildpids(parent as i32, pids.as_mut_ptr().cast(), bytes) };
        let count = usize::try_from(count).unwrap_or_default();
        if count < pids.len() || pids.len() == MAX_CHILDREN {
            if count >= MAX_CHILDREN {
                log::debug!("bounded the child process list of a harness descendant");
            }
            pids.truncate(count);
            return pids
                .into_iter()
                .filter_map(|pid| u32::try_from(pid).ok().filter(|pid| *pid > 0))
                .collect();
        }
        pids.resize((pids.len() * 4).min(MAX_CHILDREN), 0);
    }
}

fn process(pid: u32) -> Option<Process> {
    let info = process_info(pid)?;
    Some(Process {
        parent: info.pbi_ppid,
        group: info.pbi_pgid,
        start: Start(info.pbi_start_tvsec, info.pbi_start_tvusec),
    })
}

pub(super) fn leader_start(pid: u32) -> Option<[u64; 2]> {
    let info = process_info(pid)?;
    (pid > 1
        && info.pbi_pgid == pid
        && info.pbi_status != libc::SZOMB
        && info.pbi_uid == rustix::process::geteuid().as_raw())
    .then_some([info.pbi_start_tvsec, info.pbi_start_tvusec])
}

pub(super) fn executable(pid: u32) -> Option<Vec<u8>> {
    let mut path = [0; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: proc_pidpath writes at most the buffer length.
    let count = unsafe {
        libc::proc_pidpath(
            i32::try_from(pid).ok()?,
            path.as_mut_ptr().cast(),
            path.len() as u32,
        )
    };
    if count <= 0 {
        return None;
    }
    Some(
        std::ffi::CStr::from_bytes_until_nul(&path)
            .ok()?
            .to_bytes()
            .to_vec(),
    )
}

pub(super) fn boot_identity() -> Option<String> {
    let mut value = [0; 64];
    let mut length = value.len();
    // SAFETY: the key is nul terminated and length gives the size of value.
    // A null new value makes this a read-only sysctl call.
    let result = unsafe {
        libc::sysctlbyname(
            c"kern.bootsessionuuid".as_ptr(),
            value.as_mut_ptr().cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    if result != 0 {
        return None;
    }
    let id = std::ffi::CStr::from_bytes_until_nul(value.get(..length)?)
        .ok()?
        .to_str()
        .ok()?;
    (!id.is_empty()).then(|| id.to_owned())
}

fn process_info(pid: u32) -> Option<libc::proc_bsdinfo> {
    let mut info = MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = size_of::<libc::proc_bsdinfo>() as i32;
    // SAFETY: the buffer has room for exactly one proc_bsdinfo.
    let written = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if written != size {
        return None;
    }
    // SAFETY: proc_pidinfo wrote the complete structure.
    let info = unsafe { info.assume_init() };
    (info.pbi_pid == pid && info.pbi_start_tvsec != 0).then_some(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_descendants_cannot_hide_a_later_detached_child() {
        let mut tracker = Detached::default();
        let leader = 10;
        let stamp = |pid| Start(pid as u64, 0);
        let branch = 11;
        let detached = 400;
        let ordinary = |pid, parent| Process {
            parent,
            group: leader,
            start: stamp(pid),
        };
        let mut snapshot = HashMap::from([(leader, ordinary(leader, 1))]);
        let direct: Vec<_> = (branch..branch + MAX_RETAINED as u32).collect();
        snapshot.extend(direct.iter().map(|&pid| (pid, ordinary(pid, leader))));
        tracker.observe(
            leader,
            |pid| snapshot.get(&pid).copied(),
            |pid| {
                if pid == leader {
                    direct.clone()
                } else {
                    Vec::new()
                }
            },
            MAX_SCAN,
        );
        snapshot.insert(
            detached,
            Process {
                group: detached,
                ..ordinary(detached, branch)
            },
        );
        tracker.observe(
            leader,
            |pid| snapshot.get(&pid).copied(),
            |pid| match pid {
                p if p == leader => direct.clone(),
                p if p == branch => vec![detached],
                _ => Vec::new(),
            },
            MAX_SCAN,
        );
        assert_eq!(
            tracker.retained,
            HashMap::from([(detached, stamp(detached))])
        );
    }

    #[test]
    fn a_full_root_scan_cannot_starve_a_detached_grandchild() {
        let mut tracker = Detached::default();
        let leader = 10;
        let stamp = |pid| Start(pid as u64, 0);
        let branch = 11;
        let detached = 5000;
        let ordinary = |pid, parent| Process {
            parent,
            group: leader,
            start: stamp(pid),
        };
        let mut snapshot = HashMap::from([(leader, ordinary(leader, 1))]);
        let direct: Vec<_> = (branch..branch + MAX_SCAN as u32).collect();
        snapshot.extend(direct.iter().map(|&pid| (pid, ordinary(pid, leader))));
        tracker.observe(
            leader,
            |pid| snapshot.get(&pid).copied(),
            |pid| {
                if pid == leader {
                    direct.clone()
                } else {
                    Vec::new()
                }
            },
            MAX_SCAN,
        );
        snapshot.insert(
            detached,
            Process {
                group: detached,
                ..ordinary(detached, branch)
            },
        );
        tracker.observe(
            leader,
            |pid| snapshot.get(&pid).copied(),
            |pid| match pid {
                p if p == leader => direct.clone(),
                p if p == branch => vec![detached],
                _ => Vec::new(),
            },
            MAX_SCAN,
        );
        for _ in 0..4 {
            tracker.observe(
                leader,
                |pid| snapshot.get(&pid).copied(),
                |pid| match pid {
                    p if p == leader => direct.clone(),
                    p if p == branch => vec![detached],
                    _ => Vec::new(),
                },
                MAX_SCAN,
            );
        }
        assert_eq!(
            tracker.retained,
            HashMap::from([(detached, stamp(detached))])
        );
    }

    #[test]
    fn stop_continues_the_polled_scan_of_a_wide_tree() {
        let leader = 10;
        let first = 11;
        let detached = 20_000;
        let stamp = |pid| Start(pid as u64, 0);
        let ordinary = |pid, parent| Process {
            parent,
            group: leader,
            start: stamp(pid),
        };
        let direct: Vec<_> = (first..first + 10_000).collect();
        let mut snapshot = HashMap::from([(leader, ordinary(leader, 1))]);
        snapshot.extend(direct.iter().map(|&pid| (pid, ordinary(pid, leader))));
        // Under the sibling visited last, since siblings are taken from the
        // end of the list.
        snapshot.insert(
            detached,
            Process {
                group: detached,
                ..ordinary(detached, first)
            },
        );
        let lookup = |pid| snapshot.get(&pid).copied();
        let children = |pid| match pid {
            p if p == leader => direct.clone(),
            p if p == first => vec![detached],
            _ => Vec::new(),
        };
        let mut tracker = Detached::default();
        tracker.observe(leader, lookup, children, MAX_SCAN);
        assert!(tracker.retained.is_empty());
        // The first Stop scan (Term) continues from the polled frontier.
        tracker.observe_for_stop(leader, lookup, children);
        assert_eq!(
            tracker.retained,
            HashMap::from([(detached, stamp(detached))])
        );
        // The last one (Kill) keeps what the earlier scans found.
        tracker.observe_for_stop(leader, lookup, children);
        assert!(tracker.retained.contains_key(&detached));
    }

    #[test]
    fn only_unexpected_detached_signal_failures_produce_a_local_diagnostic() {
        let mut tracker = Detached::default();
        let process = Process {
            parent: 1,
            group: 23,
            start: Start(100, 456),
        };
        tracker.retain(23, process.start);
        let messages = |error| {
            crate::test_log::capture(|| {
                tracker.signal_with(20, Signal::TERM, |_| Some(process), |_, _| Err(error));
            })
        };
        assert!(messages(Errno::SRCH).is_empty());
        let errors = messages(Errno::PERM);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("a detached harness process could not be stopped"));
    }

    #[test]
    fn retained_identity_survives_reparenting_and_excludes_reused_pids() {
        let start = Start(100, 456);
        let read_now = Process {
            parent: 1,
            group: 23,
            start,
        };
        assert!(same_detached_process(read_now, start, 20));
        assert!(!same_detached_process(read_now, Start(100, 455), 20));
        assert!(!same_detached_process(read_now, start, 23));
    }
}
