use std::env::{JoinPathsError, join_paths};
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::{Harness, paths, session_environment};

/// The paths and limits discovery may use. No login data is accepted here.
#[derive(Clone)]
pub struct Environment {
    /// An absolute home directory for installer lookups and the harness's `HOME`.
    pub home: PathBuf,
    /// The person's `PATH`, in order. Relative and empty entries are ignored.
    pub path: Vec<PathBuf>,
    /// The variables harness processes are started with, apart from `HOME`
    /// and `PATH`. The caller passes the same ones its drivers will use, so a
    /// probe sees the login a turn would see. Supply only non-credential settings.
    pub variables: Vec<(OsString, OsString)>,
    /// Additional absolute bin directories supplied by the caller, for example an
    /// explicit npm prefix's `bin` directory or a custom Homebrew prefix.
    pub additional_bins: Vec<PathBuf>,
    /// System fallback directories. Tests can replace them with stand-in paths.
    pub system_bins: Vec<PathBuf>,
    /// An existing, empty directory to run the probes and open the ACP session in.
    pub probe_directory: PathBuf,
    /// Maximum time for each version or login probe, excluding process cleanup.
    pub probe_timeout: Duration,
    pub(crate) skipped_shell_profiles: Vec<&'static str>,
}

impl fmt::Debug for Environment {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Environment")
            .finish_non_exhaustive()
    }
}

impl Environment {
    /// Build an environment with the standard macOS system bin directories.
    pub fn macos(home: PathBuf, path: Vec<PathBuf>, probe_directory: PathBuf) -> Self {
        Self {
            home,
            path,
            variables: Vec::new(),
            additional_bins: Vec::new(),
            system_bins: paths::SYSTEM_BINS.iter().map(PathBuf::from).collect(),
            probe_directory,
            probe_timeout: Duration::from_secs(5),
            skipped_shell_profiles: Vec::new(),
        }
    }

    /// Names of profile locations ignored because their paths were relative.
    pub fn skipped_shell_profiles(&self) -> &[&'static str] {
        &self.skipped_shell_profiles
    }

    pub(crate) fn variables_for(
        &self,
        harness: Harness,
        executable: &Path,
        search_dirs: &[PathBuf],
    ) -> Result<Vec<(OsString, OsString)>, JoinPathsError> {
        let path = join_paths(
            executable
                .parent()
                .into_iter()
                .chain(search_dirs.iter().map(PathBuf::as_path)),
        )?;
        let nested = self
            .variables
            .iter()
            .any(|(name, _)| session_environment::is_nested(name));
        let mut variables = self
            .variables
            .iter()
            .filter(|(name, value)| {
                name != "HOME"
                    && name != "PATH"
                    && session_environment::for_launch(harness, name, value, nested)
            })
            .cloned()
            .collect::<Vec<_>>();
        variables.push(("HOME".into(), self.home.clone().into_os_string()));
        variables.push(("PATH".into(), path));
        Ok(variables)
    }

    pub fn validate(&self) -> Result<(), EnvironmentError> {
        if !self.home.is_absolute() {
            return Err(EnvironmentError::RelativeHome);
        }
        if !self.probe_directory.is_absolute() {
            return Err(EnvironmentError::RelativeProbeDirectory);
        }
        Ok(())
    }
}

/// The caller supplied a path that would depend on the ambient working directory.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EnvironmentError {
    RelativeHome,
    RelativeProbeDirectory,
}

impl fmt::Display for EnvironmentError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::RelativeHome => "discovery needs an absolute home directory",
            Self::RelativeProbeDirectory => "discovery needs an absolute probe directory",
        })
    }
}

impl std::error::Error for EnvironmentError {}
