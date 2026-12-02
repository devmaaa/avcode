//! Deliberately limited Codex app-server dialogue for the first connection.

mod client;
mod turn;

use std::time::{Duration, Instant};

use avcode_events::PermissionMode;
use serde_json::json;

use crate::codex::{catalogue, protocol, settings::Settings};
use crate::harness_version::{MIN_CODEX_VERSION, supported_codex};

use super::files::Files;
use super::launch::{LOGIN_ARGS, Launch, SERVER_ARGS, VERSION_ARGS};
use super::process::{self, End, Pipes};
use super::wire::Wire;
use super::{DiagnosticError, OneTurn, Result};

use self::client::{Budget, Client};

const HANDSHAKE_TIME: Duration = Duration::from_secs(8);
const QUIET: Duration = Duration::from_millis(150);

pub(super) async fn handshake(launch: &Launch, files: &mut Files) -> Result<String> {
    let mut wire = Wire::new(files.trace("handshake.ndjson")?)?;
    let result = async {
        let version = verify_version(
            launch,
            &mut wire,
            VersionCheck::Handshake(launch.required_version.as_deref()),
            Instant::now() + process::PROBE_TIME,
        )
        .await?;
        verify_login(launch, &mut wire, Instant::now() + process::PROBE_TIME).await?;
        let command = launch.command(SERVER_ARGS)?;
        let deadline = Instant::now() + HANDSHAKE_TIME;
        let end = process::run(command, deadline, |pipes| async {
            let Pipes {
                input,
                output,
                stderr,
            } = pipes;
            let mut client =
                Client::new(input, output, &mut wire, files, Budget::Handshake, deadline);
            let conversation = async {
                client.initialize(&launch.profile, &version).await?;
                client.quiet(None).await?;
                client.close(None).await
            };
            let ((), diagnostics) = tokio::try_join!(conversation, process::bounded(stderr))?;
            Ok(((), diagnostics.len()))
        })
        .await?;
        server_exit(&mut wire, end)?;
        Ok(version)
    }
    .await;
    finish(&mut wire, &result)?;
    result
}

pub(super) async fn one_turn(
    launch: &Launch,
    files: &mut Files,
    turn: &OneTurn,
    attempt: usize,
    version: &str,
) -> Result<usize> {
    let filename = if attempt == 1 {
        "turn-1.ndjson"
    } else {
        "turn-2.ndjson"
    };
    let mut wire = Wire::new(files.trace(filename)?)?;
    let deadline = Instant::now() + turn.deadline;
    let result = async {
        wire.entry(json!({"event":"turn_attempt", "attempt":attempt, "owner_acknowledged_uncertain":attempt == 2}))?;
        verify_version(launch, &mut wire, VersionCheck::OneTurn(version), deadline.min(Instant::now() + process::PROBE_TIME)).await?;
        verify_login(launch, &mut wire, deadline.min(Instant::now() + process::PROBE_TIME)).await?;
        let command = launch.command(SERVER_ARGS)?;
        let folder = launch.working_folder();
        let cwd = folder.to_str().ok_or(DiagnosticError::new("The working folder needs a UTF-8 path."))?;
        let end = process::run(command, deadline, |pipes| async {
            let Pipes { input, output, stderr } = pipes;
            let mut client = Client::new(input, output, &mut wire, files, Budget::OneTurn { sent: 0 }, deadline);
            let conversation = async {
                client.initialize(&launch.profile, version).await?;
                let thread = open_thread(&mut client, turn, cwd).await?;
                client.turn(&thread, turn).await
            };
            let (answer, diagnostics) = tokio::try_join!(conversation, process::bounded(stderr))?;
            Ok((answer, diagnostics.len()))
        }).await?;
        server_exit(&mut wire, end)
    }.await;
    finish(&mut wire, &result)?;
    if result.is_ok() {
        files.mark_completed()?;
    }
    result
}

async fn open_thread<'a>(
    client: &mut Client<'_>,
    turn: &'a OneTurn,
    cwd: &'a str,
) -> Result<turn::Thread<'a>> {
    let page = client
        .rpc(2, "model/list", protocol::list_models(None))
        .await?;
    let offered = catalogue::from_pages(&[page])
        .and_then(|catalogue| {
            catalogue
                .model(&turn.model)
                .and_then(|model| model.reasoning_levels.clone())
        })
        .is_some_and(|levels| levels.contains(&turn.reasoning_level));
    if !offered {
        return Err(DiagnosticError::new(
            "The first Codex catalogue page did not offer the chosen model and reasoning level.",
        ));
    }

    let settings = Settings::for_mode(PermissionMode::ReadOnly);
    let mut params = protocol::thread_params(cwd, settings, None);
    params["model"] = json!(turn.model);
    params["modelProvider"] = json!("openai");
    let report = client.rpc(3, "thread/start", params).await?;
    let id = settings.thread_id(&report, "thread/start", cwd)
        .map_err(|_| DiagnosticError::new("Codex did not report the exact Read only working folder, sandbox, policy and reviewer."))?;
    if report["model"] != turn.model
        || report["modelProvider"] != "openai"
        || !report["serviceTier"].is_null()
        || report
            .get("instructionSources")
            .is_some_and(|sources| sources.as_array().is_none_or(|sources| !sources.is_empty()))
        || report["thread"]["turns"]
            .as_array()
            .is_none_or(|turns| !turns.is_empty())
    {
        return Err(DiagnosticError::new(
            "Codex did not open a fresh thread on the chosen model.",
        ));
    }
    let thread = turn::Thread {
        id,
        cwd,
        settings,
        model: &turn.model,
    };
    if let Some(settings) = client.opening_settings.take() {
        thread.settings_report(&settings)?;
    }
    client.quiet(Some(&thread)).await?;
    client
        .wire
        .entry(json!({"event":"read_only_setup_verified"}))?;
    Ok(thread)
}

enum VersionCheck<'a> {
    Handshake(Option<&'a str>),
    OneTurn(&'a str),
}

impl VersionCheck<'_> {
    fn verify(self, version: &str, supported: bool) -> Result<()> {
        const RESTART: &str = "Start with Describe in a new diagnostic directory.";
        if !supported {
            let floor = format!("The oldest supported Codex release is {MIN_CODEX_VERSION}.");
            let message = match self {
                Self::OneTurn(saved) => format!(
                    "Codex now reports {version}. Handshake verified {saved}. {floor} {RESTART}"
                ),
                Self::Handshake(_) => format!("Codex reported {version}. {floor}"),
            };
            return Err(DiagnosticError::new(message));
        }
        match self {
            Self::OneTurn(saved) if version != saved => Err(DiagnosticError::new(format!(
                "Codex now reports {version}. Handshake verified {saved}. {RESTART}"
            ))),
            Self::Handshake(Some(pin)) if version != pin => Err(DiagnosticError::new(format!(
                "Codex reported {version}. This diagnostic requires exactly {pin}."
            ))),
            _ => Ok(()),
        }
    }
}

async fn verify_version(
    launch: &Launch,
    wire: &mut Wire,
    check: VersionCheck<'_>,
    deadline: Instant,
) -> Result<String> {
    let (stdout, stderr, status) = probe(launch, wire, VERSION_ARGS, "version", deadline).await?;
    let output = if stdout.is_empty() { &stderr } else { &stdout };
    let (version, supported) = (status == Some(0))
        .then(|| std::str::from_utf8(output).ok())
        .flatten()
        .and_then(|line| {
            codex_release(
                line.strip_suffix("\r\n")
                    .or_else(|| line.strip_suffix('\n'))
                    .unwrap_or(line),
            )
        })
        .ok_or(DiagnosticError::new(
            "The checked executable did not report a Codex release as codex-cli <version>.",
        ))?;
    check.verify(version, supported)?;
    wire.entry(json!({"event":"version_verified", "version":version}))?;
    Ok(version.to_owned())
}

fn codex_release(line: &str) -> Option<(&str, bool)> {
    let version = line.strip_prefix("codex-cli ")?;
    supported_codex(version).map(|supported| (version, supported))
}

#[cfg(test)]
#[test]
fn diagnostic_release_verdict_matches_the_app() {
    use crate::harness_version::{CODEX_VERSIONS, supported_codex};

    for (version, expected) in CODEX_VERSIONS {
        let verdict = codex_release(&format!("codex-cli {version}")).map(|(_, accepted)| accepted);
        assert_eq!(verdict, expected, "{version:?}");
        assert_eq!(verdict, supported_codex(version), "{version:?}");
    }
}

async fn verify_login(launch: &Launch, wire: &mut Wire, deadline: Instant) -> Result<()> {
    let (stdout, stderr, status) =
        probe(launch, wire, LOGIN_ARGS, "login_status", deadline).await?;
    let class = classify_login(text(&stdout), text(&stderr), status)?;
    wire.entry(json!({"event":"login_verified", "class":class}))
}

#[derive(PartialEq, Eq)]
enum Login {
    ChatGpt,
    ApiKey,
    SignedOut,
}

fn classify_login(
    stdout: Option<&str>,
    stderr: Option<&str>,
    exit: Option<i32>,
) -> Result<&'static str> {
    let selected = match stdout {
        Some("" | "WARNING: proceeding without PATH aliases") => stderr.and_then(login_kind),
        status => status.and_then(login_kind),
    };
    let contradictory = [stdout, stderr].into_iter().flatten().any(|stream| {
        stream.lines().map(str::trim).any(|line| {
            line.starts_with("Error checking login status:")
                || (selected != Some(Login::SignedOut)
                    && matches!(line, "Not logged in" | "Authentication required"))
        })
    }) || stderr
        .and_then(login_kind)
        .is_some_and(|kind| Some(kind) != selected);
    if contradictory {
        return Err(unknown_login());
    }
    match (exit, selected) {
        (Some(1), Some(Login::SignedOut)) => Err(signed_out()),
        (Some(0), Some(Login::ChatGpt)) => Ok("chatgpt"),
        (Some(0), Some(Login::ApiKey)) => Ok("api_key"),
        _ => Err(unknown_login()),
    }
}

fn login_kind(status: &str) -> Option<Login> {
    match status {
        "Not logged in" => Some(Login::SignedOut),
        "Logged in using ChatGPT" => Some(Login::ChatGpt),
        status if masked_api_key(status) => Some(Login::ApiKey),
        _ => None,
    }
}

fn masked_api_key(status: &str) -> bool {
    let mut lines = status.lines();
    let mask = lines.next().and_then(|line| {
        line.strip_prefix("API key configured - ")
            .or_else(|| line.strip_prefix("Logged in using an API key - "))
    });
    let masked = mask.is_some_and(|mask| {
        mask == "***"
            || mask.split_once("***").is_some_and(|(head, tail)| {
                head.len() == 8
                    && tail.len() == 5
                    && [head, tail].into_iter().all(|value| {
                        value
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
                    })
            })
    });
    masked
        && matches!(
            lines.next(),
            None | Some("Authentication is checked when you send a request.")
        )
        && lines.next().is_none()
}

fn text(bytes: &[u8]) -> Option<&str> {
    std::str::from_utf8(bytes).ok().map(str::trim)
}

fn signed_out() -> DiagnosticError {
    DiagnosticError::new(
        "Codex is signed out. Sign in through the official CLI in the prepared profile and start a fresh diagnostic.",
    )
}

fn unknown_login() -> DiagnosticError {
    DiagnosticError::new(
        "Codex did not report an unambiguous OpenAI login in the prepared profile.",
    )
}

async fn probe(
    launch: &Launch,
    wire: &mut Wire,
    args: &[&str],
    name: &'static str,
    deadline: Instant,
) -> Result<(Vec<u8>, Vec<u8>, Option<i32>)> {
    let command = launch.command(args)?;
    wire.entry(json!({"event":"probe_start", "probe":name}))?;
    let end = process::run(command, deadline, |pipes| async {
        drop(pipes.input);
        tokio::try_join!(
            process::bounded(pipes.output),
            process::bounded(pipes.stderr)
        )
    })
    .await?;
    let code = end.exit.and_then(|exit| exit.code());
    let lengths = end
        .result
        .as_ref()
        .ok()
        .map(|(out, err)| (out.len(), err.len()));
    wire.entry(json!({"event":"probe_exit", "probe":name, "code":code, "deadline":end.deadline, "stream_bytes":lengths}))?;
    let (stdout, stderr) = end.result?;
    Ok((stdout, stderr, code))
}

fn server_exit<T>(wire: &mut Wire, end: End<(T, usize)>) -> Result<T> {
    use std::os::unix::process::ExitStatusExt as _;
    let code = end.exit.and_then(|exit| exit.code());
    let signal = end.exit.and_then(|exit| exit.signal());
    let stderr = end.result.as_ref().ok().map(|(_, bytes)| *bytes);
    wire.tail(json!({"event":"server_exit", "code":code, "signal":signal, "group":end.group, "deadline":end.deadline, "stderr_bytes":stderr}))?;
    let (value, _) = end.result?;
    if code == Some(0) {
        Ok(value)
    } else {
        Err(DiagnosticError::new(
            "Codex app-server did not exit successfully.",
        ))
    }
}

fn finish<T>(wire: &mut Wire, result: &Result<T>) -> Result<()> {
    let failure = result.as_ref().err().map(|error| error.0.as_ref());
    wire.tail(json!({"event":"stage_end", "failure":failure}))
}
