//! Test-only replay harness. Read a plan from replay.json in the working
//! directory, validate stdin messages, and play the specified stdout lines.

mod descendants;
mod mcp;
mod patterns;

use std::env;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use self::patterns::Captures;

#[derive(Deserialize)]
struct Plan {
    args: Vec<String>,
    #[serde(default)]
    env: Vec<(String, String)>,
    #[serde(default)]
    env_absent: Vec<String>,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Step {
    Expect(Value),
    ExpectSubset(Value),
    McpStart(mcp::RegistrationSource),
    McpStartPath(PathBuf),
    McpPrepare(mcp::RegistrationSource),
    #[cfg(unix)]
    McpProxy(PathBuf),
    McpSend(Value),
    McpReceive(Value),
    McpClose,
    ExpectLine(String),
    ReadInputPrefix(usize),
    Emit(PathBuf),
    Stdout(String),
    Stderr(String),
    Repeat {
        text: String,
        count: usize,
    },
    Exit(u8),
    Hang,
    #[cfg(unix)]
    CloseInput,
    Lock(PathBuf),
    SpawnDescendant {
        path: PathBuf,
        ignore_term: bool,
        #[serde(default)]
        detached: bool,
    },
    Write {
        path: PathBuf,
        text: String,
    },
    WaitFile(PathBuf),
    ReplacePlan(Value),
}

fn replay(args: &[String]) -> io::Result<u8> {
    if let [flag, path] = args
        && flag == "--replay-descendant"
    {
        return descendants::hold_lock(Path::new(path));
    }

    let plan: Plan = serde_json::from_reader(File::open("replay.json")?)?;
    let mut captures = Captures::default();
    captures.insert("pid", std::process::id().to_string());
    verify_launch(&plan, args, &mut captures)?;
    if let Some(session) = args.iter().find_map(|arg| arg.strip_prefix("--resume=")) {
        captures.insert("session", session.to_owned());
    }

    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    let mut locks = Vec::new();
    let mut prefix = Vec::new();
    let mut bridge = mcp::Replay::default();
    for step in plan.steps {
        let exact = matches!(&step, Step::Expect(_));
        match step {
            Step::Expect(expected) | Step::ExpectSubset(expected) => {
                let message =
                    check_input(&mut stdin, &expected, &mut captures, exact, &mut prefix)?;
                bridge.observe(&message);
            }
            Step::McpStart(source) => bridge.start(source, args, &mut captures)?,
            Step::McpStartPath(path) => bridge.start_path(&path)?,
            Step::McpPrepare(source) => {
                bridge.prepare(source, args, &mut captures)?;
            }
            #[cfg(unix)]
            Step::McpProxy(path) => bridge.proxy(&path)?,
            Step::McpSend(message) => bridge.send(&message, &captures)?,
            Step::McpReceive(expected) => bridge.receive(&expected, &mut captures)?,
            Step::McpClose => bridge.close()?,
            Step::ExpectLine(expected) => {
                let mut line = String::new();
                stdin.read_line(&mut line)?;
                if line != captures.expand(&expected)? {
                    return Err(io::Error::other("unexpected bytes on stdin"));
                }
            }
            Step::ReadInputPrefix(bytes) => {
                let mut read = vec![0; bytes];
                stdin.read_exact(&mut read)?;
                prefix.extend(read);
            }
            Step::Emit(path) => emit_file(&path, &mut stdout, &captures)?,
            Step::Stdout(text) => stdout.write_all(captures.expand(&text)?.as_bytes())?,
            Step::Stderr(text) => io::stderr().write_all(captures.expand(&text)?.as_bytes())?,
            Step::Repeat { text, count } => {
                for _ in 0..count {
                    stdout.write_all(text.as_bytes())?;
                }
            }
            Step::Exit(code) => return Ok(code),
            Step::Hang => {
                io::copy(&mut stdin, &mut io::sink())?;
            }
            #[cfg(unix)]
            Step::CloseInput => rustix::stdio::dup2_stdin(File::open("/dev/null")?)?,
            Step::Lock(path) => locks.push(descendants::lock_file(&path)?),
            Step::SpawnDescendant {
                path,
                ignore_term,
                detached,
            } => {
                descendants::spawn(&path, ignore_term, detached)?;
            }
            Step::Write { path, text } => fs::write(path, captures.expand(&text)?)?,
            Step::WaitFile(path) => {
                while !path.try_exists()? {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            Step::ReplacePlan(plan) => {
                serde_json::to_writer(File::create("replay.next.json")?, &plan)?;
                fs::rename("replay.next.json", "replay.json")?;
            }
        }
        stdout.flush()?;
    }

    // Let the driver keep this process alive between turns. Unexpected
    // additional input is a test failure.
    if stdin.bytes().next().is_some() {
        return Err(io::Error::other(
            "unexpected stdin after the final replay step",
        ));
    }
    Ok(0)
}

fn verify_launch(plan: &Plan, args: &[String], captures: &mut Captures) -> io::Result<()> {
    if args.len() != plan.args.len()
        || !args
            .iter()
            .zip(&plan.args)
            .all(|(actual, expected)| captures.match_text(expected, actual))
    {
        return Err(io::Error::other(format!("unexpected arguments: {args:?}")));
    }
    for (name, value) in &plan.env {
        if env::var(name).ok().as_deref() != Some(value) {
            return Err(io::Error::other(format!("unexpected value for {name}")));
        }
    }
    for name in &plan.env_absent {
        if env::var_os(name).is_some() {
            return Err(io::Error::other(format!(
                "unexpected inherited variable {name}"
            )));
        }
    }
    Ok(())
}

fn check_input(
    stdin: &mut impl BufRead,
    expected: &Value,
    captures: &mut Captures,
    exact: bool,
    prefix: &mut Vec<u8>,
) -> io::Result<Value> {
    let mut line = String::from_utf8(std::mem::take(prefix)).map_err(io::Error::other)?;
    stdin.read_line(&mut line)?;
    let message = serde_json::from_str::<Value>(&line)?;
    let matches = if exact {
        Captures::matches
    } else {
        Captures::matches_subset
    };
    if !matches(captures, expected, &message) {
        return Err(io::Error::other(format!(
            "unexpected stdin: {message}; expected {expected}"
        )));
    }
    Ok(message)
}

fn emit_file(path: &Path, stdout: &mut impl Write, captures: &Captures) -> io::Result<()> {
    for line in BufReader::new(File::open(path)?).lines() {
        let line = line?;
        if !line.is_empty() && !line.starts_with('#') {
            writeln!(stdout, "{}", captures.expand(&line)?)?;
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    if args == [avcode_mcp_bridge::COMMAND] {
        avcode_mcp_bridge::run();
        return ExitCode::SUCCESS;
    }
    match replay(&args) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            if env::var_os("AVCODE_REPLAY_MCP_DIAGNOSTICS").is_some() {
                let _ = fs::write("mcp-replay-error", error.to_string());
            }
            let _ = writeln!(io::stderr(), "Replay harness: {error}");
            ExitCode::FAILURE
        }
    }
}
