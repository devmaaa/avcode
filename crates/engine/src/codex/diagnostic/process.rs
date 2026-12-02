//! Owns the hard wall-clock stop independently of the protocol conversation.

use std::future::Future;
use std::process::{ExitStatus, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncReadExt as _};
use tokio::process::{ChildStderr, ChildStdin, ChildStdout, Command};

use crate::harness_process::{ProcessGroups, leader::wait_for_exit};

use super::{DiagnosticError, Result};

pub(super) const PROBE_TIME: Duration = Duration::from_secs(5);
const REAP_TIME: Duration = Duration::from_secs(1);
const OUTPUT_LIMIT: u64 = 32 * 1024;

pub(super) struct Pipes {
    pub(super) input: ChildStdin,
    pub(super) output: ChildStdout,
    pub(super) stderr: ChildStderr,
}

pub(super) struct End<T> {
    pub(super) result: Result<T>,
    pub(super) exit: Option<ExitStatus>,
    pub(super) group: u32,
    pub(super) deadline: bool,
}

pub(super) async fn run<T, F>(
    mut command: Command,
    deadline: Instant,
    work: impl FnOnce(Pipes) -> F,
) -> Result<End<T>>
where
    F: Future<Output = Result<T>>,
{
    if Instant::now() >= deadline {
        return Err(DiagnosticError::new(
            "The deadline elapsed before launching Codex.",
        ));
    }
    let groups = ProcessGroups::default();
    let watchdog = Watchdog::start(groups.clone(), deadline)?;
    let (mut child, group) = groups
        .spawn(
            command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped()),
            None,
        )
        .map_err(|_| DiagnosticError::new("Could not start the checked Codex executable."))?;
    let result = tokio::time::timeout_at(deadline.into(), async {
        let pipes = Pipes {
            input: child.stdin.take().ok_or(missing_pipe())?,
            output: child.stdout.take().ok_or(missing_pipe())?,
            stderr: child.stderr.take().ok_or(missing_pipe())?,
        };
        let value = work(pipes).await?;
        wait_for_exit(group.pid()).await?;
        Ok(value)
    })
    .await;
    // Stop the group before reaping its leader, which pins the group ID.
    let expired = watchdog.finish() || result.is_err();
    let exit = tokio::time::timeout(REAP_TIME, child.wait())
        .await
        .ok()
        .and_then(std::result::Result::ok);
    Ok(End {
        result: if expired {
            Err(DiagnosticError::new(
                "Codex exceeded the diagnostic deadline. Its local process group was stopped.",
            ))
        } else {
            result.unwrap_or(Err(DiagnosticError::new("The Codex diagnostic timed out.")))
        },
        exit,
        group: group.pid(),
        deadline: expired,
    })
}

fn missing_pipe() -> DiagnosticError {
    DiagnosticError::new("A diagnostic process pipe is missing.")
}

struct Watchdog {
    stop: Option<mpsc::Sender<()>>,
    worker: Option<thread::JoinHandle<bool>>,
}

impl Watchdog {
    fn start(groups: ProcessGroups, deadline: Instant) -> Result<Self> {
        let (stop, receive) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("avcode-codex-stop".into())
            .spawn(move || {
                let expired = receive
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    == Err(RecvTimeoutError::Timeout);
                groups.shutdown();
                expired
            })?;
        Ok(Self {
            stop: Some(stop),
            worker: Some(worker),
        })
    }

    fn finish(mut self) -> bool {
        self.stop_and_join()
    }

    fn stop_and_join(&mut self) -> bool {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        self.worker
            .take()
            .is_some_and(|worker| worker.join().unwrap_or(true))
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        self.stop_and_join();
    }
}

pub(super) async fn bounded(pipe: impl AsyncRead + Unpin) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    pipe.take(OUTPUT_LIMIT + 1).read_to_end(&mut output).await?;
    if output.len() as u64 > OUTPUT_LIMIT {
        return Err(DiagnosticError::new(
            "A Codex diagnostic stream exceeded 32 KiB.",
        ));
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watchdog_expires_before_the_protocol_caller_returns() {
        let watchdog = Watchdog::start(
            ProcessGroups::default(),
            Instant::now() + Duration::from_millis(20),
        )
        .unwrap();
        let until = Instant::now() + Duration::from_secs(1);
        while !watchdog.worker.as_ref().unwrap().is_finished() {
            assert!(
                Instant::now() < until,
                "watchdog did not expire independently"
            );
            thread::sleep(Duration::from_millis(5));
        }
        assert!(watchdog.finish());
    }
}
