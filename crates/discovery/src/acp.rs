use std::path::Path;
use std::pin::pin;
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Take};
use tokio::process::{ChildStdin, ChildStdout};
use tokio::time::timeout;

use crate::acp_message::{self, Message, Request};
use crate::process::{OUTPUT_LIMIT, Probe, Process, check_limit, collect, missing_pipe};
use crate::{LoginKind, LoginState, ProbeFailure};

const SHUTDOWN_GRACE: Duration = Duration::from_millis(100);

pub(crate) async fn check(
    probe: &Probe<'_>,
    version: &mut Option<String>,
) -> Result<LoginState, ProbeFailure> {
    let mut process = probe.spawn(&["acp"], true)?;
    let result = timeout(
        probe.environment.probe_timeout,
        exchange(&mut process, probe, version),
    )
    .await;
    process
        .finish(result.unwrap_or(Err(ProbeFailure::TimedOut)))
        .await
}

async fn exchange(
    process: &mut Process,
    probe: &Probe<'_>,
    version: &mut Option<String>,
) -> Result<LoginState, ProbeFailure> {
    let stdin = process.child.stdin.take().ok_or(missing_pipe())?;
    let stdout = process.child.stdout.take().ok_or(missing_pipe())?;
    let stderr = process.child.stderr.take().ok_or(missing_pipe())?;
    let directory = &probe.environment.probe_directory;
    let mut protocol = pin!(run_protocol(stdin, stdout, process, directory, version));
    let mut stderr = pin!(collect(stderr));
    let (reply, diagnostics) = tokio::select! {
        biased;
        collected = &mut stderr => {
            let diagnostics = collected?;
            (protocol.await, Some(diagnostics))
        }
        reply = &mut protocol => {
            let diagnostics = if reply.is_err() {
                timeout(SHUTDOWN_GRACE, &mut stderr).await.ok().transpose()?
            } else {
                None
            };
            (reply, diagnostics)
        }
    };
    if reply.is_err()
        && let Some(diagnostics) = diagnostics
    {
        probe.observe_launch_failure(crate::LaunchFailure::from_output(&diagnostics));
    }
    reply
}

async fn run_protocol(
    mut stdin: ChildStdin,
    stdout: ChildStdout,
    process: &Process,
    directory: &Path,
    version: &mut Option<String>,
) -> Result<LoginState, ProbeFailure> {
    let mut frames = Frames {
        reader: BufReader::new(stdout).take(OUTPUT_LIMIT + 1),
        line: Vec::new(),
    };
    let state = handshake(&mut stdin, &mut frames, directory, version).await?;
    drop(stdin);

    // Some stdio servers exit on EOF and others wait for the client to terminate them.
    // Give an exiting server a chance to report a failure before terminating the group.
    let status = match timeout(SHUTDOWN_GRACE, async {
        tokio::try_join!(frames.finish(), process.wait_for_exit())
    })
    .await
    {
        Ok(status) => Some(status?.1),
        Err(_) => process.exit_status()?,
    };
    if let Some(status) = status
        && status.code != Some(0)
    {
        return Err(ProbeFailure::UnexpectedExit { code: status.code });
    }
    Ok(state)
}

async fn handshake(
    stdin: &mut ChildStdin,
    frames: &mut Frames,
    directory: &Path,
    version: &mut Option<String>,
) -> Result<LoginState, ProbeFailure> {
    send(stdin, acp_message::initialize()).await?;
    match frames.reply(Request::Initialize).await? {
        Message::AuthRequired => return Ok(LoginState::NotSignedIn),
        Message::Initialized(reported) => *version = reported,
        _ => return Err(ProbeFailure::UnrecognizedOutput),
    }

    send(stdin, acp_message::new_session(directory)?).await?;
    match frames.reply(Request::NewSession).await? {
        Message::AuthRequired => Ok(LoginState::NotSignedIn),
        Message::Accepted => Ok(LoginState::SignedIn {
            kind: LoginKind::Unspecified,
        }),
        _ => Err(ProbeFailure::UnrecognizedOutput),
    }
}

async fn send(stdin: &mut ChildStdin, request: Value) -> Result<(), ProbeFailure> {
    let mut line = request.to_string();
    line.push('\n');
    stdin.write_all(line.as_bytes()).await?;
    Ok(())
}

struct Frames {
    reader: Take<BufReader<ChildStdout>>,
    line: Vec<u8>,
}

impl Frames {
    async fn read(&mut self) -> Result<bool, ProbeFailure> {
        self.line.clear();
        let bytes = self.reader.read_until(b'\n', &mut self.line).await?;
        check_limit(self.reader.limit())?;
        if bytes != 0 && self.line.last() != Some(&b'\n') {
            return Err(ProbeFailure::UnrecognizedOutput);
        }
        Ok(bytes != 0)
    }

    async fn reply(&mut self, request: Request) -> Result<Message, ProbeFailure> {
        while self.read().await? {
            let message = acp_message::parse(&self.line, Some(request))?;
            if message != Message::Notification {
                return Ok(message);
            }
        }
        Err(missing_pipe())
    }

    async fn finish(&mut self) -> Result<(), ProbeFailure> {
        while self.read().await? {
            acp_message::parse(&self.line, None)?;
        }
        Ok(())
    }
}
