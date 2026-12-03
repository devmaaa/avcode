use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::Duration;

use rustix::io::Errno;
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};
use tokio::time::{sleep, timeout};

use crate::{Environment, ExecutableIdentity, Harness, LaunchFailure, ProbeFailure, ProbeIoKind};

pub(crate) const OUTPUT_LIMIT: u64 = 32 * 1024;
const CLEANUP_LIMIT: Duration = Duration::from_secs(1);

pub(crate) struct Probe<'a> {
    pub(crate) harness: Harness,
    pub(crate) environment: &'a Environment,
    pub(crate) search_dirs: &'a [PathBuf],
    executable: &'a Path,
    identity: &'a ExecutableIdentity,
    launch_failure: OnceLock<LaunchFailure>,
}

impl<'a> Probe<'a> {
    pub(crate) fn new(
        harness: Harness,
        environment: &'a Environment,
        search_dirs: &'a [PathBuf],
        executable: &'a Path,
        identity: &'a ExecutableIdentity,
    ) -> Self {
        Self {
            harness,
            environment,
            search_dirs,
            executable,
            identity,
            launch_failure: OnceLock::new(),
        }
    }

    pub(crate) fn launch_failure(&self) -> Option<LaunchFailure> {
        self.launch_failure.get().copied()
    }

    pub(crate) fn observe_launch_failure(&self, kind: Option<LaunchFailure>) {
        if let Some(kind) = kind {
            let _ = self.launch_failure.set(kind);
        }
    }

    pub(crate) fn spawn(&self, args: &[&str], use_stdin: bool) -> Result<Process, ProbeFailure> {
        let variables = self
            .environment
            .variables_for(self.harness, self.executable, self.search_dirs)
            .map_err(|_| ProbeFailure::Spawn {
                kind: ProbeIoKind::InvalidInput,
            })?;
        let mut command = Command::new(self.executable);
        command
            .args(args)
            .env_clear()
            .envs(variables)
            .current_dir(&self.environment.probe_directory)
            .stdin(if use_stdin {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if self.harness == Harness::Antigravity {
            // A probe must not make the harness replace itself.
            command.env("AGY_CLI_DISABLE_AUTO_UPDATE", "true");
        }
        if self.harness == Harness::ClaudeCode {
            command.env("CLAUDE_CODE_ENTRYPOINT", "avcode");
        }
        if !self.identity.matches(self.executable) {
            self.observe_launch_failure(Some(LaunchFailure::ExecutableChanged));
            return Err(ProbeFailure::Spawn {
                kind: ProbeIoKind::InvalidData,
            });
        }
        Process::spawn(&mut command).map_err(|error| {
            self.observe_launch_failure(LaunchFailure::from_spawn(
                &error,
                self.executable,
                &self.environment.probe_directory,
            ));
            ProbeFailure::Spawn {
                kind: error.kind().into(),
            }
        })
    }

    pub(crate) async fn capture(&self, args: &[&str]) -> Result<Output, ProbeFailure> {
        let mut process = self.spawn(args, false)?;
        let result = timeout(self.environment.probe_timeout, process.capture()).await;
        process
            .finish(result.unwrap_or(Err(ProbeFailure::TimedOut)))
            .await
    }

    pub(crate) fn classify_failed_output(&self, output: &Output) {
        if output.code.is_some_and(|code| code != 0) {
            self.observe_launch_failure(
                LaunchFailure::from_output(&output.stderr)
                    .or_else(|| LaunchFailure::from_output(&output.stdout)),
            );
        }
    }
}

pub(crate) struct Output {
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
    pub(crate) code: Option<i32>,
}

pub(crate) struct Exit {
    pub(crate) code: Option<i32>,
}

pub(crate) struct Process {
    pub(crate) child: Child,
    group: Option<Pid>,
}

impl Process {
    pub(crate) fn spawn(command: &mut Command) -> io::Result<Self> {
        command.process_group(0);
        Self::spawn_group_leader(command)
    }

    #[allow(unsafe_code)]
    pub(crate) fn spawn_in_session(command: &mut Command) -> io::Result<Self> {
        // SAFETY: setsid is async-signal-safe. The callback only calls it and
        // converts its errno. The new session and process group both use the PID.
        unsafe {
            command.pre_exec(|| rustix::process::setsid().map(|_| ()).map_err(Into::into));
        }
        Self::spawn_group_leader(command)
    }

    fn spawn_group_leader(command: &mut Command) -> io::Result<Self> {
        let child = command.kill_on_drop(true).spawn()?;
        let group = child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .and_then(Pid::from_raw)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing process group"))?;
        Ok(Self {
            child,
            group: Some(group),
        })
    }

    pub(crate) async fn capture(&mut self) -> Result<Output, ProbeFailure> {
        let stdout = self.child.stdout.take().ok_or(missing_pipe())?;
        let stderr = self.child.stderr.take().ok_or(missing_pipe())?;
        let (stdout, stderr, status) =
            tokio::try_join!(collect(stdout), collect(stderr), self.wait_for_exit())?;
        Ok(Output {
            stdout,
            stderr,
            code: status.code,
        })
    }

    pub(crate) async fn wait_for_exit(&self) -> Result<Exit, ProbeFailure> {
        loop {
            if let Some(status) = self.exit_status()? {
                return Ok(status);
            }
            sleep(Duration::from_millis(10)).await;
        }
    }

    pub(crate) fn exit_status(&self) -> Result<Option<Exit>, ProbeFailure> {
        let group = self.group.ok_or(missing_pipe())?;
        // Keep the leader unreaped until the group's descendants have been signalled.
        // The kernel cannot recycle the leader's PID as a different group's ID yet.
        let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
        match waitid(WaitId::Pid(group), options) {
            Ok(status) => Ok(status.map(|status| Exit {
                code: status.exit_status(),
            })),
            Err(Errno::INTR) => Ok(None),
            Err(error) => Err(io::Error::from(error).into()),
        }
    }

    pub(crate) async fn finish<T>(
        mut self,
        result: Result<T, ProbeFailure>,
    ) -> Result<T, ProbeFailure> {
        self.kill_group()?;
        timeout(CLEANUP_LIMIT, self.child.wait())
            .await
            .map_err(|_| ProbeFailure::Cleanup {
                kind: ProbeIoKind::TimedOut,
            })?
            .map_err(|error| ProbeFailure::Cleanup {
                kind: error.kind().into(),
            })?;
        result
    }

    fn kill_group(&mut self) -> Result<(), ProbeFailure> {
        if let Some(group) = self.group {
            match kill_process_group(group, Signal::KILL) {
                Ok(()) | Err(Errno::SRCH) => self.group = None,
                // Darwin reports an existing group with no signalable members as
                // EPERM, including while the leader is still exiting. finish()
                // separately bounds how long it waits for that leader to exit.
                #[cfg(target_os = "macos")]
                Err(Errno::PERM) => self.group = None,
                Err(error) => {
                    return Err(ProbeFailure::Cleanup {
                        kind: io::Error::from(error).kind().into(),
                    });
                }
            }
        }
        Ok(())
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.kill_group();
    }
}

pub(crate) async fn collect(reader: impl AsyncRead + Unpin) -> Result<Vec<u8>, ProbeFailure> {
    let mut reader = reader.take(OUTPUT_LIMIT + 1);
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes).await?;
    check_limit(reader.limit())?;
    Ok(bytes)
}

pub(crate) fn check_limit(remaining: u64) -> Result<(), ProbeFailure> {
    if remaining == 0 {
        Err(ProbeFailure::OutputLimit)
    } else {
        Ok(())
    }
}

pub(crate) fn missing_pipe() -> ProbeFailure {
    ProbeFailure::Io {
        kind: ProbeIoKind::BrokenPipe,
    }
}
