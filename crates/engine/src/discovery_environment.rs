//! Inputs for the discovery worker, assembled fresh on each run.

use std::borrow::Cow;
use std::env;
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use avcode_discovery::{
    Environment, EnvironmentError, Search, ShellEnvironmentUnavailable, inherited_variables,
    merge_launchctl_path, merge_login_shell,
};
use avcode_events::{DiscoveryFailure, Harness, HarnessSet};
use tempfile::TempDir;
use uuid::Uuid;

const PATH_CAPTURE_TIMEOUT: Duration = Duration::from_secs(2);

/// The environment harnesses are looked for in and started in once found.
#[derive(Debug)]
pub struct DiscoveryEnvironment {
    probes: Option<Environment>,
    shell: Option<(PathBuf, Duration)>,
    launchctl: Option<(PathBuf, Duration)>,
    configured: Vec<(Harness, PathBuf)>,
    pub(crate) harnesses: HarnessSet,
    pub(crate) pins: [Option<PathBuf>; 3],
}

impl DiscoveryEnvironment {
    /// Uses caller-supplied probe inputs, with no system shell or launchctl.
    pub fn new(probes: Environment) -> Self {
        Self::with_probes(Some(probes))
    }

    /// Read the process environment on the worker so failures can be retried.
    pub fn from_process() -> Self {
        let mut inputs = Self::with_probes(None);
        if cfg!(target_os = "macos") {
            inputs = inputs.with_launchctl("/bin/launchctl", PATH_CAPTURE_TIMEOUT);
        }
        inputs
    }

    fn with_probes(probes: Option<Environment>) -> Self {
        Self {
            probes,
            shell: None,
            launchctl: None,
            configured: Vec::new(),
            harnesses: HarnessSet::ALL,
            pins: Default::default(),
        }
    }

    pub fn checking(mut self, harnesses: HarnessSet) -> Self {
        self.harnesses = harnesses;
        self
    }

    /// Use an explicitly selected shell with the supplied home and PATH.
    pub fn with_login_shell(mut self, path: impl Into<PathBuf>, timeout: Duration) -> Self {
        self.shell = Some((path.into(), timeout));
        self
    }

    /// Override the macOS PATH lookup. Prepared runs supply a stand-in here.
    pub fn with_launchctl(mut self, path: impl Into<PathBuf>, timeout: Duration) -> Self {
        self.launchctl = Some((path.into(), timeout));
        self
    }

    /// Prefer a caller-selected launcher for this harness during discovery.
    pub fn with_executable(mut self, harness: Harness, path: impl Into<PathBuf>) -> Self {
        self.configured.retain(|(kind, _)| *kind != harness);
        self.configured.push((harness, path.into()));
        self
    }

    /// Apply the absolute launcher pinned in avcode's preferences.
    pub fn with_pin(mut self, harness: Harness, path: PathBuf) -> Self {
        if let Some(index) = harness.index().filter(|_| path.is_absolute()) {
            self.pins[index] = Some(path);
        }
        self
    }

    pub(crate) fn configure_search<'a>(&'a self, search: Search<'a>) -> Search<'a> {
        self.configured.iter().fold(
            search.checking(self.harnesses),
            |search, (harness, path)| search.with_executable(*harness, path),
        )
    }

    pub(crate) async fn prepare_shell(&self, probes: &mut Cow<'_, Environment>) -> Option<String> {
        let shell = self
            .shell
            .clone()
            .or_else(|| self.probes.is_none().then(process_shell).flatten());
        let failure = if let Some((shell, timeout)) = shell {
            match merge_login_shell(probes.to_mut(), &shell, timeout, Uuid::new_v4().as_u128())
                .await
            {
                Ok(()) => return skipped_profiles(probes),
                Err(failure) => failure,
            }
        } else if self.probes.is_none() || self.launchctl.is_some() {
            ShellEnvironmentUnavailable::Unavailable
        } else {
            return None;
        };
        let fallback = match &self.launchctl {
            Some((path, timeout)) => {
                match merge_launchctl_path(probes.to_mut(), path, *timeout).await {
                    Ok(()) => "Discovery read PATH from the macOS login session.",
                    Err(_) => {
                        "Couldn’t read PATH from the macOS login session. Discovery used inherited PATH and known install folders."
                    }
                }
            }
            None => "Discovery used inherited PATH and known install folders.",
        };
        let mut warning = format!("{failure} {fallback}");
        if let Some(profiles) = skipped_profiles(probes) {
            warning.push('\n');
            warning.push_str(&profiles);
        }
        Some(warning)
    }

    pub(crate) fn probe_inputs(
        &self,
    ) -> Result<(Cow<'_, Environment>, Option<TempDir>), DiscoveryFailure> {
        let (probes, directory) = if let Some(probes) = &self.probes {
            (Cow::Borrowed(probes), None)
        } else {
            let (probes, directory) = process_inputs(env::var_os("HOME"))?;
            (Cow::Owned(probes), Some(directory))
        };
        probes.validate().map_err(|reason| match reason {
            EnvironmentError::RelativeHome => DiscoveryFailure::RelativeHome,
            EnvironmentError::RelativeProbeDirectory => DiscoveryFailure::RelativeProbeDirectory,
        })?;
        if !probes.probe_directory.is_dir() {
            return Err(DiscoveryFailure::ProbeDirectoryUnavailable);
        }
        Ok((probes, directory))
    }
}

fn skipped_profiles(probes: &Environment) -> Option<String> {
    let names = probes.skipped_shell_profiles();
    (!names.is_empty()).then(|| {
        format!(
            "Discovery ignored {} from the login shell because profile locations must use absolute paths.",
            names.join(", ")
        )
    })
}

fn process_shell() -> Option<(PathBuf, Duration)> {
    env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|path| (path, PATH_CAPTURE_TIMEOUT))
}

fn process_inputs(home: Option<OsString>) -> Result<(Environment, TempDir), DiscoveryFailure> {
    let home = home
        .map(PathBuf::from)
        .ok_or(DiscoveryFailure::MissingHome)?;
    if !home.is_absolute() {
        return Err(DiscoveryFailure::RelativeHome);
    }
    let path = env::var_os("PATH").map_or_else(Vec::new, |path| env::split_paths(&path).collect());
    let directory = tempfile::Builder::new()
        .prefix("avcode-discovery-")
        .tempdir()
        .map_err(|_| DiscoveryFailure::ProbeDirectoryUnavailable)?;
    let probe_directory = directory
        .path()
        .canonicalize()
        .map_err(|_| DiscoveryFailure::ProbeDirectoryUnavailable)?;
    let mut probes = Environment::macos(home, path, probe_directory);
    probes.variables = inherited_variables();
    Ok((probes, directory))
}

#[cfg(test)]
#[test]
fn an_unset_home_fails_discovery_before_the_worker_uses_the_machine() {
    assert!(matches!(
        process_inputs(None),
        Err(DiscoveryFailure::MissingHome)
    ));
}
