//! Coordinates spawning and stopping groups, including synchronous engine shutdown.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tokio::process::{Child, Command};

use avcode_discovery::LaunchFailure;
use avcode_events::ThreadId;

use super::identity::ProcessIdentity;
use super::journal::{ProcessJournal, ProcessRecord};
use super::{LaunchPlan, ProcessError};

pub(super) const TERM_GRACE: Duration = Duration::from_millis(120);
const POLL: Duration = Duration::from_millis(10);
const MAX_LIVE_PROCESSES: usize = 16;
#[cfg(target_os = "macos")]
pub(super) const OBSERVATION_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, Default)]
pub(crate) struct ProcessGroups(Arc<Mutex<Registry>>, Option<ThreadId>);

#[derive(Debug, Default)]
struct Registry {
    closed: bool,
    groups: HashMap<u32, Registration>,
    journal: Option<ProcessJournal>,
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
pub(crate) struct Group {
    registry: ProcessGroups,
    pid: u32,
    token: Arc<()>,
}

impl ProcessGroups {
    pub(crate) fn with_thread(&self, thread: ThreadId) -> Self {
        Self(self.0.clone(), Some(thread))
    }

    pub(crate) fn set_journal(&self, journal: ProcessJournal) {
        lock(&self.0).journal = Some(journal);
    }

    pub(crate) fn spawn(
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
            if registry.groups.len() >= MAX_LIVE_PROCESSES {
                log::warn!("harness launch refused at the {MAX_LIVE_PROCESSES}-process limit");
                return Err(ProcessError::Spawn(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "avcode has reached the limit for live harness processes",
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
            let group = Group {
                registry: self.clone(),
                pid,
                token,
            };
            let saved = registry.record(pid, self.1.as_ref());
            drop(registry);
            if let Err(error) = saved {
                group.stop_blocking();
                return Err(ProcessError::Spawn(error));
            }
            Ok((child, group))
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
            let Registry {
                groups, journal, ..
            } = &mut *registry;
            groups.retain(|&pid, registration| !stop_group(journal, pid, registration));
            if !registry.groups.is_empty() {
                std::thread::sleep(POLL);
            }
        }
    }
}

impl Registry {
    #[cfg(unix)]
    fn record(&mut self, pid: u32, thread: Option<&ThreadId>) -> io::Result<()> {
        let Some(journal) = &mut self.journal else {
            return Ok(());
        };
        let thread =
            thread.ok_or_else(|| io::Error::other("a harness requires an owning thread"))?;
        let Some(identity) = ProcessIdentity::read(pid) else {
            // An already exiting leader cannot resume a session. Keep the
            // child and its pipes so the driver can classify its exit.
            return if super::leader::has_exited(pid)? {
                Ok(())
            } else {
                Err(io::Error::other("could not verify the new harness process"))
            };
        };
        journal.insert(ProcessRecord {
            thread: thread.clone(),
            pid,
            identity,
        })
    }
}

fn stop_group(
    journal: &mut Option<ProcessJournal>,
    pid: u32,
    registration: &mut Registration,
) -> bool {
    if !registration.stop.signal(pid) {
        return false;
    }
    if let Some(journal) = journal
        && let Err(error) = journal.remove(pid)
    {
        log::warn!("could not remove stopped harness process record: {error}");
    }
    true
}

impl Group {
    pub(crate) fn pid(&self) -> u32 {
        self.pid
    }

    pub(super) fn engine_is_shutting_down(&self) -> bool {
        lock(&self.registry.0).closed
    }

    pub(super) fn refresh_executable(&self) {
        let mut registry = lock(&self.registry.0);
        if registry
            .groups
            .get(&self.pid)
            .is_some_and(|registration| Arc::ptr_eq(&registration.token, &self.token))
            && let Some(journal) = &mut registry.journal
            && let Err(error) = journal.refresh_executable(self.pid)
        {
            log::warn!("could not update harness process executable: {error}");
        }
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
        let Registry {
            groups, journal, ..
        } = &mut *registry;
        let Some(registration) = groups
            .get_mut(&self.pid)
            .filter(|registration| Arc::ptr_eq(&registration.token, &self.token))
        else {
            return true;
        };
        if stop_group(journal, self.pid, registration) {
            groups.remove(&self.pid);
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
pub(super) fn group_exists(pid: u32) -> bool {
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

#[cfg(all(test, unix))]
#[test]
fn process_admission_refuses_a_spawn_when_all_slots_are_occupied() {
    let groups = ProcessGroups::default();
    let directory = tempfile::tempdir().unwrap();
    for pid in 100..116 {
        lock(&groups.0).groups.insert(
            pid,
            Registration {
                token: Arc::new(()),
                stop: Termination::default(),
            },
        );
    }
    let mut command = Command::new(directory.path().join("unavailable"));
    let error = groups.spawn(&mut command, None).unwrap_err();
    assert!(
        matches!(error, ProcessError::Spawn(error) if error.kind() == io::ErrorKind::WouldBlock)
    );
}
