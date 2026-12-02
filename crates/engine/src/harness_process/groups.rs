//! Coordinates spawning and stopping groups, including synchronous engine shutdown.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tokio::process::{Child, Command};

use avcode_discovery::LaunchFailure;

use super::{LaunchPlan, ProcessError};

const TERM_GRACE: Duration = Duration::from_millis(120);
const POLL: Duration = Duration::from_millis(10);
#[cfg(target_os = "macos")]
pub(super) const OBSERVATION_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, Default)]
pub(crate) struct ProcessGroups(Arc<Mutex<Registry>>);

#[derive(Debug, Default)]
struct Registry {
    closed: bool,
    groups: HashMap<u32, Registration>,
}

#[derive(Debug)]
struct Registration {
    token: Arc<()>,
    stop: Termination,
}

#[derive(Debug, Default)]
struct Termination {
    deadline: Option<Instant>,
    #[cfg(target_os = "linux")]
    detached: super::detached::Detached,
    #[cfg(target_os = "macos")]
    detached: super::macos::Detached,
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Term,
    Wait,
    Kill,
    AlreadyStopped,
}

#[derive(Clone, Debug)]
pub(super) struct Group {
    registry: ProcessGroups,
    pid: u32,
    token: Arc<()>,
}

impl ProcessGroups {
    pub(super) fn spawn(
        &self,
        command: &mut Command,
        plan: Option<&LaunchPlan>,
    ) -> Result<(Child, Group), ProcessError> {
        #[cfg(unix)]
        {
            let mut registry = lock(&self.0);
            if registry.closed {
                return Err(ProcessError::Spawn(io::Error::other(
                    "the engine is shutting down",
                )));
            }
            let program = Path::new(command.as_std().get_program());
            if let Some(plan) = plan {
                plan.verify(program).map_err(ProcessError::Launch)?;
            }
            let mut child = command
                .process_group(0)
                .kill_on_drop(true)
                .spawn()
                .map_err(|error| {
                    let command = command.as_std();
                    let folder = command.get_current_dir().unwrap_or(Path::new("."));
                    LaunchFailure::from_spawn(&error, Path::new(command.get_program()), folder)
                        .map_or(ProcessError::Spawn(error), ProcessError::Launch)
                })?;
            let Some(pid) = child.id() else {
                let _ = child.start_kill();
                return Err(ProcessError::Spawn(io::Error::other(
                    "the process has no id",
                )));
            };
            let token = Arc::new(());
            registry.groups.insert(
                pid,
                Registration {
                    token: token.clone(),
                    stop: Termination::default(),
                },
            );
            Ok((
                child,
                Group {
                    registry: self.clone(),
                    pid,
                    token,
                },
            ))
        }
        #[cfg(not(unix))]
        {
            let _ = (command, plan);
            Err(ProcessError::Spawn(io::Error::new(
                io::ErrorKind::Unsupported,
                "harness processes require Unix process groups",
            )))
        }
    }

    pub(crate) fn shutdown(&self) {
        let mut registry = lock(&self.0);
        registry.closed = true;
        // Signal all groups on each pass so they receive TERM in parallel.
        // Holding the lock also prevents concurrent spawns during shutdown.
        while !registry.groups.is_empty() {
            registry
                .groups
                .retain(|&pid, registration| !registration.stop.signal(pid));
            if !registry.groups.is_empty() {
                std::thread::sleep(POLL);
            }
        }
    }
}

impl Group {
    pub(super) fn pid(&self) -> u32 {
        self.pid
    }

    pub(super) fn engine_is_shutting_down(&self) -> bool {
        lock(&self.registry.0).closed
    }

    pub(super) async fn stop(&self) {
        while !self.stop_step() {
            tokio::time::sleep(POLL).await;
        }
    }

    pub(super) fn stop_blocking(&self) {
        while !self.stop_step() {
            std::thread::sleep(POLL);
        }
    }

    /// Advance cleanup while draining stdout after the leader exits.
    pub(super) fn leader_exited(&self) {
        self.stop_step();
    }

    #[cfg(target_os = "macos")]
    pub(super) fn observe_descendants(&self) {
        let mut registry = lock(&self.registry.0);
        if let Some(registration) = registry.groups.get_mut(&self.pid)
            && Arc::ptr_eq(&registration.token, &self.token)
            && registration.stop.deadline.is_none()
        {
            registration.stop.detached.capture(self.pid);
        }
    }

    fn stop_step(&self) -> bool {
        let mut registry = lock(&self.registry.0);
        let Some(registration) = registry
            .groups
            .get_mut(&self.pid)
            .filter(|registration| Arc::ptr_eq(&registration.token, &self.token))
        else {
            return true;
        };
        if registration.stop.signal(self.pid) {
            registry.groups.remove(&self.pid);
            return true;
        }
        false
    }
}

impl Termination {
    fn action(&mut self, now: Instant, group_exists: bool) -> Action {
        if !group_exists {
            return Action::AlreadyStopped;
        }
        match self.deadline {
            None => {
                self.deadline = Some(now + TERM_GRACE);
                Action::Term
            }
            Some(deadline) if now < deadline => Action::Wait,
            Some(_) => Action::Kill,
        }
    }

    fn signal(&mut self, pid: u32) -> bool {
        let live = group_exists(pid);
        #[cfg(target_os = "linux")]
        let live = {
            if self.deadline.is_none() {
                self.detached.capture(pid);
            }
            live || !self.detached.is_empty()
        };
        #[cfg(target_os = "macos")]
        let live = {
            if self.deadline.is_none() {
                self.detached.capture_for_stop(pid);
            }
            live || !self.detached.is_empty(pid)
        };
        match self.action(Instant::now(), live) {
            Action::Term => {
                signal(pid, false);
                #[cfg(target_os = "linux")]
                self.detached.signal(rustix::process::Signal::TERM);
                #[cfg(target_os = "macos")]
                self.detached.signal(pid, rustix::process::Signal::TERM);
            }
            Action::Wait => {}
            Action::Kill => {
                #[cfg(target_os = "linux")]
                {
                    self.detached.capture(pid);
                    self.detached.signal(rustix::process::Signal::KILL);
                }
                #[cfg(target_os = "macos")]
                {
                    self.detached.capture_for_stop(pid);
                    self.detached.signal(pid, rustix::process::Signal::KILL);
                }
                signal(pid, true);
                return true;
            }
            Action::AlreadyStopped => return true,
        }
        false
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(unix)]
fn signal(pid: u32, force: bool) {
    use rustix::io::Errno;
    use rustix::process::{Pid, Signal, kill_process_group};

    if let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw)
        && let Err(error) = kill_process_group(pid, if force { Signal::KILL } else { Signal::TERM })
        && error != Errno::SRCH
    {
        log::warn!("a harness process group could not be stopped: {error}");
    }
}

#[cfg(unix)]
fn group_exists(pid: u32) -> bool {
    use rustix::io::Errno;
    use rustix::process::{Pid, test_kill_process_group};

    i32::try_from(pid)
        .ok()
        .and_then(Pid::from_raw)
        .is_some_and(|pid| test_kill_process_group(pid) != Err(Errno::SRCH))
}

#[cfg(not(unix))]
fn signal(_pid: u32, _force: bool) {}

#[cfg(not(unix))]
fn group_exists(_pid: u32) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sends_term_once_and_kills_only_surviving_groups_after_grace() {
        let now = Instant::now();
        let mut stop = Termination::default();
        assert_eq!(stop.action(now, true), Action::Term);
        assert_eq!(stop.action(now + TERM_GRACE / 2, true), Action::Wait);
        assert_eq!(stop.action(now + TERM_GRACE, false), Action::AlreadyStopped);
        assert_eq!(stop.action(now + TERM_GRACE, true), Action::Kill);
    }
}
