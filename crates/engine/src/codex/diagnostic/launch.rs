//! Resolves one explicit launch plan without discovery or inherited variables.

use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::fs;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::harness_version::supported_codex;

use super::binary::{self, Binary};
use super::{Diagnostic, DiagnosticError, Result};

pub(super) const VERSION_ARGS: &[&str] = &["--version"];
pub(super) const LOGIN_ARGS: &[&str] = &["login", "status"];
pub(super) const SERVER_ARGS: &[&str] = &[
    "-c",
    "features.goals=false",
    "-c",
    "features.memories=false",
    "-c",
    "features.multi_agent=false",
    "-c",
    "features.multi_agent_v2=false",
    "-c",
    "features.hooks=false",
    "-c",
    "features.plugins=false",
    "-c",
    "features.apps=false",
    "-c",
    "features.shell_tool=false",
    "-c",
    "web_search=\"disabled\"",
    "-c",
    "analytics.enabled=false",
    "-c",
    "model_provider=\"openai\"",
    "app-server",
];

#[derive(Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Launch {
    pub(super) binary: Binary,
    selected: PathBuf,
    pub(super) data: PathBuf,
    pub(super) profile: PathBuf,
    pub(super) required_version: Option<String>,
    profile_identity: (u64, u64),
}

impl Launch {
    pub(super) fn resolve(request: &Diagnostic) -> Result<Self> {
        if request
            .required_version
            .as_deref()
            .is_some_and(|version| supported_codex(version).is_none())
        {
            return Err(DiagnosticError::new(
                "Supply a valid Codex release with --require-version.",
            ));
        }
        for path in [&request.executable, &request.data_dir, &request.codex_home] {
            check_path(path)?;
        }
        let target = request.executable.canonicalize()?;
        let profile = request.codex_home.canonicalize()?;
        let data = future_directory(&request.data_dir)?;
        for path in [&target, &profile, &data] {
            check_path(path)?;
        }
        if data.starts_with(&profile) || profile.starts_with(&data) {
            return Err(DiagnosticError::new(
                "Use separate directories for the Codex profile and the diagnostic data.",
            ));
        }
        let metadata = profile.metadata()?;
        if !metadata.is_dir()
            || metadata.uid() != rustix::process::geteuid().as_raw()
            || metadata.mode() & 0o077 != 0
        {
            return Err(DiagnosticError::new(
                "Use a private, owner-only Codex profile directory.",
            ));
        }
        Ok(Self {
            binary: Binary::read(target)?,
            selected: request.executable.clone(),
            data,
            profile,
            required_version: request.required_version.clone(),
            profile_identity: (metadata.dev(), metadata.ino()),
        })
    }

    pub(super) fn verify_binary(&self) -> Result<()> {
        if self.selected.canonicalize()? != self.binary.path
            || Binary::read(self.binary.path.clone())? != self.binary
        {
            return Err(binary::changed());
        }
        self.binary.check_native()
    }

    pub(super) fn working_folder(&self) -> PathBuf {
        self.data.join("work")
    }

    fn environment(&self) -> [(&'static str, OsString); 5] {
        [
            ("CODEX_HOME", self.profile.clone().into_os_string()),
            ("HOME", self.data.join("home").into_os_string()),
            ("LANG", "C".into()),
            ("PATH", "/usr/bin:/bin".into()),
            ("TMPDIR", self.data.join("tmp").into_os_string()),
        ]
    }

    pub(super) fn command(&self, arguments: &[&str]) -> Result<Command> {
        self.verify_binary()?;
        let folder = self.working_folder();
        check_working_folder(&folder)?;
        let mut command = Command::new(&self.binary.path);
        command
            .args(arguments)
            .env_clear()
            .envs(self.environment())
            .current_dir(folder);
        Ok(command)
    }

    pub(super) fn description(&self) -> String {
        let passed = self.environment().map(|(name, _)| name);
        let mut withheld: Vec<_> = std::env::vars_os()
            .map(|(name, _)| name)
            .filter(|name| !passed.iter().any(|passed| name == OsStr::new(passed)))
            .collect();
        withheld.sort();
        let release = match &self.required_version {
            Some(version) => format!("exactly {version}, if supported by avcode"),
            None => "any Codex release supported by avcode".into(),
        };
        let mut description = format!(
            "Executable: {:?}\nSelection: explicit absolute path {:?}, resolved without PATH search\nRelease requirement: {release}. Handshake checks the release.\nWorking folder: {:?}\nClient name: avcode\nEnvironment names passed: {passed:?}\nEnvironment names withheld: {withheld:?}\nAll ambient values are discarded; passed names are set explicitly.\n",
            self.binary.path,
            self.selected,
            self.working_folder()
        );
        let _ = writeln!(
            description,
            "Handshake argv (zero turns): {VERSION_ARGS:?}, {LOGIN_ARGS:?}, {SERVER_ARGS:?}"
        );
        let _ = writeln!(
            description,
            "One-turn argv (one start): {VERSION_ARGS:?}, {LOGIN_ARGS:?}, {SERVER_ARGS:?}"
        );
        description
    }
}

fn check_working_folder(folder: &Path) -> Result<()> {
    for ancestor in folder.ancestors() {
        for name in [".git", ".env", "AGENTS.md", "AGENTS.override.md"] {
            match fs::symlink_metadata(ancestor.join(name)) {
                Ok(_) => {
                    return Err(DiagnosticError::new(
                        "The diagnostic working folder must be outside projects, instruction files and dotenv files.",
                    ));
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
    Ok(())
}

fn future_directory(path: &Path) -> Result<PathBuf> {
    let parent = path.parent().ok_or(DiagnosticError::new(
        "Choose a new diagnostic directory below an existing parent.",
    ))?;
    let name = path
        .file_name()
        .ok_or(DiagnosticError::new("Choose a new diagnostic directory."))?;
    let resolved = parent.canonicalize()?.join(name);
    if fs::symlink_metadata(&resolved).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(DiagnosticError::new(
            "The diagnostic directory must not be a symlink.",
        ));
    }
    Ok(resolved)
}

fn check_path(path: &Path) -> Result<()> {
    if !path.is_absolute()
        || path.to_str().is_none()
        || path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return Err(DiagnosticError::new(
            "Use absolute UTF-8 paths without parent traversal.",
        ));
    }
    let mut previous = None;
    for part in path.components() {
        let name = part.as_os_str().to_ascii_lowercase();
        if name == ".codex"
            || (matches!(previous.as_deref(), Some(name) if name == "application support")
                && (name == "avcode" || name == "avcode-dev"))
        {
            return Err(DiagnosticError::new(
                "Choose paths outside personal Codex and avcode data.",
            ));
        }
        previous = Some(name);
    }
    Ok(())
}
