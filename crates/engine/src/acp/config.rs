//! Launch configuration for a harness that speaks ACP itself.

use std::path::{Path, PathBuf};

use tokio::process::Command;

use crate::harness_process::{LaunchGuard, Process, ProcessGroups};

use super::error::Error;
use super::{connection, mode};

#[derive(Clone, Copy, Debug)]
pub(super) struct Harness {
    pub(super) name: &'static str,
    args: &'static [&'static str],
    pub(super) modes: mode::Names,
}

pub(super) const ANTIGRAVITY: Harness = Harness {
    name: "Antigravity",
    args: &["acp"],
    modes: mode::Names {
        ask: "default",
        edits: "accept-edits",
        auto: "auto",
    },
};

/// An explicitly selected executable for a native ACP harness.
#[derive(Clone)]
pub struct AcpConfig {
    pub(super) executable: PathBuf,
    pub(super) harness: Harness,
    launch: Option<LaunchGuard>,
    version: Option<String>,
}

impl std::fmt::Debug for AcpConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcpConfig")
            .field("harness", &self.harness.name)
            .finish_non_exhaustive()
    }
}

impl AcpConfig {
    /// Uses an absolute Antigravity executable path.
    pub fn antigravity(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
            harness: ANTIGRAVITY,
            launch: None,
            version: None,
        }
    }

    /// Declares the release of this explicitly selected executable. The
    /// engine then keeps the harness catalogue it reports under that release
    /// and asks for one when it holds none. Discovery supplies the release
    /// of a discovered executable.
    pub fn harness_version(mut self, version: impl Into<String>) -> Self {
        self.version = Some(version.into());
        self
    }

    pub(crate) fn declared_version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    pub(crate) fn discovered(mut self, launch: LaunchGuard) -> Self {
        self.launch = Some(launch);
        self
    }

    pub(super) fn update_needed(&self) -> bool {
        use crate::harness_version::{MIN_ANTIGRAVITY_VERSION, supported};

        self.launch.as_ref().is_some_and(LaunchGuard::update_needed)
            || self
                .version
                .as_deref()
                .and_then(|version| supported(version, MIN_ANTIGRAVITY_VERSION))
                == Some(false)
    }

    pub(super) fn allows(&self, requested: avcode_events::PermissionMode) -> bool {
        requested >= avcode_events::PermissionMode::Ask
    }

    pub(super) fn launch(
        &self,
        folder: &Path,
        groups: &ProcessGroups,
    ) -> Result<connection::Connection, Error> {
        let (process, reader) = Process::launch(
            groups,
            avcode_events::Harness::Antigravity,
            self.launch.as_ref(),
            &self.executable,
            |plan| {
                let mut command =
                    Command::new(plan.map_or(&self.executable, |plan| &plan.executable));
                if let Some(plan) = plan {
                    command.env_clear().envs(plan.variables.iter().cloned());
                }
                command.args(self.harness.args).current_dir(folder);
                command
            },
        )?;
        Ok(connection::Connection::new(process, reader))
    }
}
