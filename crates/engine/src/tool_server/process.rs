//! Verifies process ancestry using kernel process identities.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Identity {
    pid: u32,
    start: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Harness {
    Starting,
    Spawned(Option<Identity>),
}

pub(crate) fn identity(pid: u32) -> Option<Identity> {
    let (_, start) = process(pid)?;
    Some(Identity { pid, start })
}

pub(super) fn belongs(peer: Option<Identity>, harness: Harness) -> bool {
    let (Some(peer), Harness::Spawned(Some(root))) = (peer, harness) else {
        return false;
    };
    descends(peer, root, process)
}

fn descends(peer: Identity, root: Identity, read: impl Fn(u32) -> Option<(u32, u64)>) -> bool {
    let mut chain = Vec::new();
    let (mut pid, mut latest) = (peer.pid, peer.start);
    for _ in 0..256 {
        let Some((parent, start)) = read(pid) else {
            return false;
        };
        if start > latest || pid == peer.pid && start != peer.start {
            return false;
        }
        chain.push((pid, parent, start));
        if pid == root.pid {
            return start == root.start
                && chain
                    .iter()
                    .rev()
                    .all(|&(pid, parent, start)| read(pid) == Some((parent, start)));
        }
        if parent <= 1 || parent == pid {
            return false;
        }
        (pid, latest) = (parent, start);
    }
    false
}

#[cfg(target_os = "macos")]
use super::macos::process;

#[cfg(target_os = "linux")]
use crate::harness_process::process_parent_and_start as process;

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn process(_pid: u32) -> Option<(u32, u64)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reparenting_and_reused_pids_fail_closed() {
        let root = Identity { pid: 8, start: 10 };
        let peer = Identity { pid: 9, start: 20 };
        let read = |pid| match pid {
            8 => Some((1, 10)),
            9 => Some((8, 20)),
            _ => None,
        };
        assert!(descends(peer, root, read));
        assert!(!descends(Identity { start: 15, ..peer }, root, read));
        assert!(!descends(peer, Identity { start: 5, ..root }, read));
        let checks = std::cell::Cell::new(0);
        assert!(!descends(peer, root, |pid| {
            if pid == peer.pid {
                checks.set(checks.get() + 1);
                if checks.get() > 1 {
                    return Some((1, 20));
                }
            }
            read(pid)
        }));
    }
}
