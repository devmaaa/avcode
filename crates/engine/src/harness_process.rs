//! Process-group ownership and bounded stdio for harness drivers.
//! A driver keeps the Process and gives the Reader to its lifetime read task.

#[cfg(any(target_os = "linux", test))]
mod detached;
mod exchange_io;
#[cfg(target_os = "linux")]
pub(crate) use detached::process_parent_and_start;
mod groups;
mod identity;
mod input;
mod journal;
mod launch;
pub(crate) mod leader;
mod lines;
#[cfg(target_os = "macos")]
mod macos;
mod stderr;
mod utf8;
mod writes;

#[cfg(all(test, unix))]
mod tests;

use std::io;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use avcode_discovery::{LaunchFailure, inherited_variables_for};
use avcode_events::Harness;

use tokio::process::{Child, Command};
use tokio::time::Instant;

pub(crate) use self::exchange_io::with_writer;
use self::groups::Group;
pub(crate) use self::groups::ProcessGroups;
pub(crate) use self::input::{Input, WriteError};
pub(crate) use self::journal::{ProcessJournal, RestartRecovery};
pub(crate) use self::launch::{LaunchGuard, LaunchPlan};
pub(crate) use self::lines::Lines;
use self::lines::Stdout;
use self::stderr::{ErrorTail, Stderr};
pub(crate) use self::writes::Writes;

const EXIT_DRAIN: Duration = Duration::from_millis(150);

#[derive(Debug)]
pub(crate) struct Process {
    group: Group,
    pub(crate) input: Input,
    #[cfg(unix)]
    pub(crate) tool_identity: Option<crate::tool_server::process::Identity>,
}

#[derive(Debug)]
pub(crate) struct Reader {
    child: Child,
    group: Group,
    stdout: Lines<Stdout>,
    stderr: Stderr,
    drain: ExitDrain,
    first_line: bool,
    utf8_notices: Utf8Notices,
    #[cfg(target_os = "macos")]
    observe_at: Instant,
}

#[derive(Debug)]
enum ExitDrain {
    Running,
    Draining,
    Waiting(Instant),
}

#[derive(Debug)]
pub(crate) enum ProcessError {
    Spawn(io::Error),
    Launch(LaunchFailure),
    MissingPipes,
    Read(io::Error),
    Wait(io::Error),
    LineLimit,
    SetupBudget,
    Exit {
        status: Option<ExitStatus>,
        stderr: ErrorTail,
    },
    Encode(io::Error),
    Write(WriteError),
    WriteTimeout,
}

impl ProcessError {
    pub(crate) fn launch_failure(&self) -> Option<avcode_events::TurnFailure> {
        use avcode_events::TurnFailure;
        match self {
            Self::Launch(LaunchFailure::DiscoveryRequired | LaunchFailure::ExecutableChanged) => {
                Some(TurnFailure::DiscoveryStale)
            }
            Self::Launch(LaunchFailure::SelectionChanged) => Some(TurnFailure::SelectionChanged),
            Self::Launch(LaunchFailure::UpdateNeeded) => Some(TurnFailure::UpdateNeeded),
            _ => None,
        }
    }
}

impl Process {
    pub(crate) fn launch(
        groups: &ProcessGroups,
        harness: Harness,
        guard: Option<&LaunchGuard>,
        selected: &std::path::Path,
        command_for: impl FnOnce(Option<&LaunchPlan>) -> Command,
    ) -> Result<(Self, Reader), ProcessError> {
        match guard {
            Some(guard) => guard
                .with_current(selected, |plan| {
                    Self::spawn_prepared(groups, &mut command_for(Some(plan)), Some(plan))
                })
                .map_err(ProcessError::Launch)?,
            None => {
                let mut command = command_for(None);
                inherit_launch_settings(&mut command, harness);
                Self::spawn(groups, &mut command)
            }
        }
    }

    pub(crate) fn spawn(
        groups: &ProcessGroups,
        command: &mut Command,
    ) -> Result<(Self, Reader), ProcessError> {
        Self::spawn_prepared(groups, command, None)
    }

    fn spawn_prepared(
        groups: &ProcessGroups,
        command: &mut Command,
        plan: Option<&LaunchPlan>,
    ) -> Result<(Self, Reader), ProcessError> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let (mut child, group) = groups.spawn(command, plan)?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            group.stop_blocking();
            return Err(ProcessError::MissingPipes);
        };
        let reader = Reader {
            child,
            group: group.clone(),
            stdout: Lines::new(Stdout::new(stdout)),
            stderr: Stderr::new(stderr),
            drain: ExitDrain::Running,
            first_line: true,
            utf8_notices: Utf8Notices::default(),
            #[cfg(target_os = "macos")]
            observe_at: Instant::now() + groups::OBSERVATION_INTERVAL,
        };
        Ok((
            Self {
                #[cfg(unix)]
                tool_identity: crate::tool_server::process::identity(group.pid()),
                group,
                input: Input::new(stdin),
            },
            reader,
        ))
    }

    pub(crate) async fn stop(&self) {
        self.group.stop().await;
    }

    pub(crate) fn stop_blocking(&self) {
        self.group.stop_blocking();
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.group.stop_blocking();
    }
}

async fn observe_at_deadline(at: Option<Instant>) {
    if let Some(at) = at {
        tokio::time::sleep_until(at).await;
    }
}

impl Reader {
    /// Keep observing the leader while a bounded output queue has no room.
    /// Report exit through the normal path after its complete frames drain.
    pub(crate) async fn while_routing<T>(&mut self, route: impl Future<Output = T>) -> T {
        if !matches!(self.drain, ExitDrain::Running) {
            return route.await;
        }
        tokio::pin!(route);
        tokio::select! {
            biased;
            result = leader::wait_for_exit(self.group.pid()) => {
                if result.is_ok() {
                    self.drain = ExitDrain::Draining;
                    self.group.leader_exited();
                }
                route.await
            }
            result = &mut route => result,
        }
    }

    pub(crate) async fn receive(&mut self) -> Result<Vec<u8>, ProcessError> {
        let line = self.receive_line().await?;
        if std::mem::take(&mut self.first_line) {
            self.group.refresh_executable();
        }
        Ok(line)
    }

    async fn receive_line(&mut self) -> Result<Vec<u8>, ProcessError> {
        loop {
            if !matches!(self.drain, ExitDrain::Running) {
                return self.drain_stdout().await;
            }
            #[cfg(target_os = "macos")]
            let observe_at = Some(self.observe_at);
            #[cfg(not(target_os = "macos"))]
            let observe_at = None;
            tokio::select! {
                biased;
                () = observe_at_deadline(observe_at), if observe_at.is_some() => {
                    self.observe_descendants();
                }
                // Check the leader even if a descendant continuously writes.
                result = leader::wait_for_exit(self.group.pid()) => {
                    result.map_err(ProcessError::Wait)?;
                    self.drain = ExitDrain::Draining;
                }
                line = self.stdout.next() => return match line {
                    Ok(Some(line)) => Ok(self.utf8_notices.check(line)),
                    Ok(None) => self.closed_stdout().await,
                    Err(ProcessError::Read(_)) if leader::has_exited(self.group.pid()).unwrap_or(false) => {
                        Err(self.exit(true).await)
                    }
                    Err(error) => Err(error),
                },
            }
        }
    }

    fn observe_descendants(&mut self) {
        #[cfg(target_os = "macos")]
        {
            self.observe_at = Instant::now() + groups::OBSERVATION_INTERVAL;
            self.group.observe_descendants();
        }
    }

    async fn drain_stdout(&mut self) -> Result<Vec<u8>, ProcessError> {
        loop {
            self.group.leader_exited();
            match self.stdout.read_waiting().await {
                Ok(Some(line)) => return Ok(self.utf8_notices.check(line)),
                Err(ProcessError::LineLimit) => return Err(ProcessError::LineLimit),
                Err(ProcessError::Read(error)) if error.kind() == io::ErrorKind::Interrupted => {
                    continue;
                }
                Err(ProcessError::Read(error)) if error.kind() == io::ErrorKind::WouldBlock => {}
                _ => break,
            }
            let deadline = match self.drain {
                ExitDrain::Waiting(deadline) => deadline,
                _ => {
                    let deadline = Instant::now() + EXIT_DRAIN;
                    self.drain = ExitDrain::Waiting(deadline);
                    deadline
                }
            };
            if Instant::now() >= deadline {
                break;
            }
            match tokio::time::timeout_at(deadline, self.stdout.next()).await {
                Ok(Ok(Some(line))) => return Ok(self.utf8_notices.check(line)),
                Ok(Err(ProcessError::LineLimit)) => return Err(ProcessError::LineLimit),
                Ok(_) => break,
                Err(_) => {} // Recheck the pipe before honouring the deadline.
            }
        }
        Err(self.exit(true).await)
    }

    async fn closed_stdout(&mut self) -> Result<Vec<u8>, ProcessError> {
        let exited = tokio::time::timeout(EXIT_DRAIN, leader::wait_for_exit(self.group.pid()))
            .await
            .ok()
            .transpose()
            .map_err(ProcessError::Wait)?
            .is_some();
        Err(self.exit(exited).await)
    }

    pub(crate) async fn stop(&mut self) {
        self.group.stop().await;
        let _ = tokio::time::timeout(EXIT_DRAIN, self.child.wait()).await;
    }

    async fn exit(&mut self, exited: bool) -> ProcessError {
        self.stdout.discard_partial();
        // A descendant can inherit either pipe. Stop the group before
        // collecting stderr, with a bound even if a descendant escaped it.
        self.group.stop().await;
        let status = if exited {
            match self.child.wait().await {
                Ok(status) => Some(status),
                Err(error) => return ProcessError::Wait(error),
            }
        } else {
            None
        };
        if self.group.engine_is_shutting_down() {
            // The engine retires this reader with its runtime. Leave the turn
            // for shutdown recovery rather than persisting a harness crash.
            return std::future::pending().await;
        }
        let stderr = self.stderr.finish(EXIT_DRAIN).await;
        let launcher = status
            .filter(|status| !status.success())
            .and_then(|_| stderr.launch_failure());
        if let Some(kind) = launcher {
            log::debug!("harness launcher failed: {kind:?}");
            return ProcessError::Launch(kind);
        }
        log::debug!(
            "harness exited: status={:?}, stderr_bytes={}",
            status.and_then(|status| status.code()),
            stderr.len(),
        );
        ProcessError::Exit { status, stderr }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.group.stop_blocking();
    }
}

#[derive(Debug, Default)]
struct Utf8Notices {
    repaired: bool,
    damaged: bool,
}

impl Utf8Notices {
    fn check(&mut self, line: Vec<u8>) -> Vec<u8> {
        match utf8::decode(&line) {
            utf8::Frame::Clean => line,
            utf8::Frame::Repaired(repaired) => {
                if !std::mem::replace(&mut self.repaired, true) {
                    log::debug!("harness stdout contained invalid UTF-8 in display text");
                }
                repaired
            }
            utf8::Frame::Damaged => {
                if !std::mem::replace(&mut self.damaged, true) {
                    log::debug!("harness stdout contained invalid UTF-8 in an unrepairable frame");
                }
                line
            }
        }
    }
}

fn inherit_launch_settings(command: &mut Command, harness: Harness) {
    let overrides = command
        .as_std()
        .get_envs()
        .map(|(name, value)| (name.to_owned(), value.map(std::ffi::OsStr::to_owned)))
        .collect::<Vec<_>>();
    command.env_clear().envs(inherited_variables_for(harness));
    for (name, value) in overrides {
        if let Some(value) = value {
            command.env(name, value);
        } else {
            command.env_remove(name);
        }
    }
}
