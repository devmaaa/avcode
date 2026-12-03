//! Runs the bridge role using exactly the registration the driver supplied.

#[cfg(unix)]
mod proxy;

use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use avcode_mcp_bridge::{CAPABILITY_BYTES, COMMAND, REGISTRATION_ENV};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::patterns::Captures;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RegistrationSource {
    Claude,
    Codex,
    Acp,
}

#[derive(Default)]
pub(crate) struct Replay {
    offer: Value,
    bridge: Option<Bridge>,
}

struct Bridge {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl Replay {
    pub(crate) fn observe(&mut self, message: &Value) {
        if matches!(
            message["method"].as_str(),
            Some(
                "thread/start"
                    | "thread/resume"
                    | "session/new"
                    | "session/load"
                    | "session/resume"
            )
        ) {
            self.offer = message["params"].clone();
        }
    }

    pub(crate) fn start(
        &mut self,
        source: RegistrationSource,
        args: &[String],
        captures: &mut Captures,
    ) -> io::Result<()> {
        let (executable, registration) = self.prepare(source, args, captures)?;
        self.bridge = Some(Bridge::start(&executable, &registration)?);
        Ok(())
    }

    pub(crate) fn prepare(
        &self,
        source: RegistrationSource,
        args: &[String],
        captures: &mut Captures,
    ) -> io::Result<(String, String)> {
        let (name, offer) = match source {
            RegistrationSource::Claude => claude(args)?,
            RegistrationSource::Codex => codex(&self.offer)?,
            RegistrationSource::Acp => acp(&self.offer)?,
        };
        let executable = offer["command"].as_str().ok_or_else(invalid)?;
        let registration = offer["env"][REGISTRATION_ENV]
            .as_str()
            .ok_or_else(invalid)?;
        if !name.starts_with("avcode_")
            || offer["args"] != json!([COMMAND])
            || offer["env"].as_object().is_none_or(|env| env.len() != 1)
            || Path::new(executable) != std::env::current_exe()?
            || std::env::var_os(REGISTRATION_ENV).is_some()
        {
            return Err(invalid());
        }
        assert_private_ticket(registration, args, &offer)?;
        if !captures.match_text("{{mcp_server}}", &name) {
            return Err(invalid());
        }
        captures.insert("mcp_registration", registration.to_owned());
        Ok((executable.to_owned(), registration.to_owned()))
    }

    pub(crate) fn start_path(&mut self, path: &Path) -> io::Result<()> {
        let executable = std::env::current_exe()?;
        self.bridge = Some(Bridge::start(
            executable.to_str().ok_or_else(invalid)?,
            path.to_str().ok_or_else(invalid)?,
        )?);
        Ok(())
    }

    pub(crate) fn send(&mut self, message: &Value, captures: &Captures) -> io::Result<()> {
        let bridge = self.bridge.as_mut().ok_or_else(invalid)?;
        let input = bridge.input.as_mut().ok_or_else(invalid)?;
        writeln!(input, "{}", captures.expand(&message.to_string())?)?;
        input.flush()
    }

    pub(crate) fn receive(&mut self, expected: &Value, captures: &mut Captures) -> io::Result<()> {
        let bridge = self.bridge.as_mut().ok_or_else(invalid)?;
        let mut line = String::new();
        bridge.output.read_line(&mut line)?;
        let mut actual: Value = serde_json::from_str(&line)?;
        if let Some(result) = actual
            .get_mut("result")
            .filter(|result| result.get("isError").is_some())
        {
            decode_tool_result(result)?;
        }
        if captures.matches_subset(expected, &actual) {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "Unexpected MCP response: {actual}; expected {expected}"
            )))
        }
    }

    pub(crate) fn close(&mut self) -> io::Result<()> {
        self.bridge.take().ok_or_else(invalid)?.close()
    }

    #[cfg(unix)]
    pub(crate) fn proxy(&mut self, path: &Path) -> io::Result<()> {
        proxy::start(path, self.bridge.take().ok_or_else(invalid)?)
    }
}

fn decode_tool_result(result: &mut Value) -> io::Result<()> {
    if result.get("structuredContent").is_some() {
        return Err(invalid());
    }
    let [part] = result["content"]
        .as_array_mut()
        .ok_or_else(invalid)?
        .as_mut_slice()
    else {
        return Err(invalid());
    };
    if part["type"] != "text" {
        return Err(invalid());
    }
    let text = part["text"].as_str().ok_or_else(invalid)?;
    let payload: Value = serde_json::from_str(text)?;
    let compact = payload.to_string();
    if !payload.is_object() || compact != text {
        return Err(invalid());
    }
    // Match values inside the text block so replay plans can capture IDs.
    part["text"] = payload;
    Ok(())
}

impl Bridge {
    fn start(executable: &str, registration: &str) -> io::Result<Self> {
        let mut child = Command::new(executable)
            .arg(COMMAND)
            .env_clear()
            .env(REGISTRATION_ENV, registration)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let input = child.stdin.take().ok_or_else(invalid)?;
        let output = child.stdout.take().ok_or_else(invalid)?;
        Ok(Self {
            child,
            input: Some(input),
            output: BufReader::new(output),
        })
    }

    fn close(mut self) -> io::Result<()> {
        drop(self.input.take());
        if self.child.wait()?.success() {
            Ok(())
        } else {
            Err(io::Error::other("MCP bridge failed"))
        }
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn claude(args: &[String]) -> io::Result<(String, Value)> {
    let path = args
        .windows(2)
        .find(|pair| pair[0] == "--mcp-config")
        .map(|pair| PathBuf::from(&pair[1]))
        .ok_or_else(invalid)?;
    let offer: Value = serde_json::from_reader(File::open(path)?)?;
    let servers = offer["mcpServers"]
        .as_object()
        .filter(|servers| servers.len() == 1)
        .ok_or_else(invalid)?;
    servers
        .iter()
        .next()
        .map(|(key, value)| (key.clone(), value.clone()))
        .ok_or_else(invalid)
}

fn codex(offer: &Value) -> io::Result<(String, Value)> {
    let config = offer["config"].as_object().ok_or_else(invalid)?;
    let mut servers = config
        .iter()
        .filter_map(|(key, value)| Some((key.strip_prefix("mcp_servers.")?, value)));
    let (key, value) = servers.next().ok_or_else(invalid)?;
    let fields = value.as_object().ok_or_else(invalid)?;
    let expected = ["args", "command", "env", "tool_timeout_sec"];
    if servers.next().is_some()
        || fields.len() != expected.len()
        || !expected.iter().all(|key| fields.contains_key(*key))
        || !value["tool_timeout_sec"].is_u64()
    {
        return Err(invalid());
    }
    Ok((key.to_owned(), value.clone()))
}

fn acp(offer: &Value) -> io::Result<(String, Value)> {
    let [server] = offer["mcpServers"]
        .as_array()
        .ok_or_else(invalid)?
        .as_slice()
    else {
        return Err(invalid());
    };
    let [env] = server["env"].as_array().ok_or_else(invalid)?.as_slice() else {
        return Err(invalid());
    };
    if env["name"] != REGISTRATION_ENV || server.get("type").is_some() {
        return Err(invalid());
    }
    let mut server = server.clone();
    server["env"] = json!({(REGISTRATION_ENV): env["value"]});
    Ok((server["name"].as_str().ok_or_else(invalid)?.into(), server))
}

fn assert_private_ticket(path: &str, args: &[String], value: &Value) -> io::Result<()> {
    let capability = std::fs::read(path)?;
    if capability.len() != CAPABILITY_BYTES {
        return Err(invalid());
    }
    let hex: String = capability
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let has_capability = |bytes: &[u8]| {
        bytes
            .windows(capability.len())
            .any(|window| window == capability)
            || bytes
                .windows(hex.len())
                .any(|window| window == hex.as_bytes())
    };
    if args.iter().any(|arg| has_capability(arg.as_bytes()))
        || has_capability(value.to_string().as_bytes())
    {
        return Err(invalid());
    }
    Ok(())
}

fn invalid() -> io::Error {
    io::Error::other("Invalid avcode MCP registration or replay step")
}
