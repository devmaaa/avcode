//! Driver-facing registration. Debug output never includes private file paths.

use std::fmt;
use std::path::PathBuf;

use avcode_mcp_bridge::{COMMAND, REGISTRATION_ENV};
use serde_json::{Value, json};
use tempfile::NamedTempFile;
#[cfg(unix)]
use tokio::sync::watch;

pub(super) const CAPABILITIES: &str = "avcode_capabilities";
pub(super) const DELEGATE: &str = "avcode_delegate";
pub(super) const STATUS: &str = "avcode_status";
pub(super) const CANCEL: &str = "avcode_cancel";

pub(crate) struct Registration {
    pub name: String,
    pub executable: PathBuf,
    pub(super) path: PathBuf,
    #[cfg(unix)]
    pub(super) process: watch::Sender<super::process::Harness>,
    #[cfg(unix)]
    pub(super) close: super::session::Lease,
}

impl fmt::Debug for Registration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registration")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl Registration {
    pub(crate) fn attach_process(&self, _process: &crate::harness_process::Process) {
        #[cfg(unix)]
        self.process
            .send_replace(super::process::Harness::Spawned(_process.tool_identity));
    }

    pub(crate) fn claude_tool_names(&self) -> impl Iterator<Item = String> + '_ {
        [CAPABILITIES, DELEGATE, STATUS, CANCEL]
            .into_iter()
            .map(|tool| format!("mcp__{}__{tool}", self.name))
    }

    pub(crate) fn stdio(&self) -> Value {
        json!({"command":self.executable,"args":[COMMAND],
            "env":{(REGISTRATION_ENV):self.path}})
    }

    pub(crate) fn acp(&self) -> Value {
        json!({"name":self.name,"command":self.executable,"args":[COMMAND],
            "env":[{"name":REGISTRATION_ENV,"value":self.path}]})
    }

    pub(crate) fn claude_file(&self) -> std::io::Result<NamedTempFile> {
        let folder = self.path.parent().ok_or(std::io::ErrorKind::NotFound)?;
        let mut config = tempfile::Builder::new()
            .prefix("claude-")
            .suffix(".json")
            .tempfile_in(folder)?;
        serde_json::to_writer(
            config.as_file_mut(),
            &json!({"mcpServers":{(&self.name):self.stdio()}}),
        )?;
        Ok(config)
    }
}

#[cfg(unix)]
impl Drop for Registration {
    fn drop(&mut self) {
        self.close.unregister();
    }
}

pub(crate) fn own_tool<'a>(server: Option<&str>, name: &'a str) -> Option<&'a str> {
    name.strip_prefix("mcp__")
        .and_then(|name| name.split_once("__"))
        .and_then(|(candidate, tool)| (Some(candidate) == server && is_tool(tool)).then_some(tool))
}

pub(crate) fn is_tool(tool: &str) -> bool {
    matches!(tool, CAPABILITIES | DELEGATE | STATUS | CANCEL)
}

pub(crate) fn reports_unsupported(message: &str, field: &str) -> bool {
    let message = message.to_ascii_lowercase();
    message.contains(field)
        && [
            "unknown option",
            "unknown field",
            "unsupported",
            "not supported",
        ]
        .iter()
        .any(|phrase| message.contains(phrase))
}
