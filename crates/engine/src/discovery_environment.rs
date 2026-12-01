use std::borrow::Cow;
use std::env;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use avcode_discovery::{
    Environment, Harness, Search, ShellEnvironmentUnavailable, inherited_variables,
    merge_login_shell,
};
use tempfile::TempDir;
use uuid::Uuid;

const LOGIN_SHELL_TIMEOUT: Duration = Duration::from_secs(2);

/// The environment harnesses are looked for in, and started in once found.
#[derive(Debug)]
pub struct DiscoveryEnvironment {
    probes: Environment,
    probe_root: Option<TempDir>,
    shell: Option<(PathBuf, Duration)>,
    configured: Vec<(Harness, PathBuf)>,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) enum ShellEnvironment {
    #[default]
    Inherited,
    Loaded,
    Fallback(ShellEnvironmentUnavailable),
}

impl DiscoveryEnvironment {
    /// Uses caller-supplied probe inputs.
    pub fn new(probes: Environment) -> Self {
        Self {
            probes,
            probe_root: None,
            shell: None,
            configured: Vec::new(),
        }
    }

    /// Assembles the inputs for discovery on this machine. Call only when
    /// avcode is ready to probe real harnesses. The engine owns the temporary
    /// probe root and gives each run an empty subdirectory.
    pub fn from_process() -> io::Result<Self> {
        let home = env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "Discovery needs an absolute HOME directory.",
                )
            })?;
        let path =
            env::var_os("PATH").map_or_else(Vec::new, |path| env::split_paths(&path).collect());
        let probe_directory = tempfile::Builder::new()
            .prefix("avcode-discovery-")
            .tempdir()?;
        let mut probes = Environment::macos(home, path, probe_directory.path().canonicalize()?);
        probes.variables = inherited_variables();
        let shell = env::var_os("SHELL")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute());
        Ok(Self {
            probes,
            probe_root: Some(probe_directory),
            shell: shell.map(|path| (path, LOGIN_SHELL_TIMEOUT)),
            configured: Vec::new(),
        })
    }

    /// Use an explicitly selected shell with the supplied home and PATH.
    pub fn with_login_shell(mut self, path: impl Into<PathBuf>, timeout: Duration) -> Self {
        self.shell = Some((path.into(), timeout));
        self
    }

    /// Prefer a caller-selected launcher for this harness during discovery.
    pub fn with_executable(mut self, harness: Harness, path: impl Into<PathBuf>) -> Self {
        self.configured.retain(|(kind, _)| *kind != harness);
        self.configured.push((harness, path.into()));
        self
    }

    pub(crate) fn configure_search<'a>(&'a self, search: Search<'a>) -> Search<'a> {
        self.configured
            .iter()
            .fold(search, |search, (harness, path)| {
                search.with_executable(*harness, path)
            })
    }

    pub(crate) async fn prepare_shell(
        &self,
        probes: &mut Cow<'_, Environment>,
    ) -> ShellEnvironment {
        if let Some((shell, timeout)) = &self.shell {
            match merge_login_shell(probes.to_mut(), shell, *timeout, Uuid::new_v4().as_u128())
                .await
            {
                Ok(()) => ShellEnvironment::Loaded,
                Err(reason) => ShellEnvironment::Fallback(reason),
            }
        } else if self.probe_root.is_some() {
            ShellEnvironment::Fallback(ShellEnvironmentUnavailable::Unavailable)
        } else {
            ShellEnvironment::Inherited
        }
    }

    pub(crate) fn probe_inputs(&self) -> io::Result<(Cow<'_, Environment>, Option<TempDir>)> {
        if self.probe_root.is_none() {
            return Ok((Cow::Borrowed(&self.probes), None));
        }
        let directory = tempfile::tempdir_in(&self.probes.probe_directory)?;
        let mut probes = self.probes.clone();
        probes.probe_directory = directory.path().to_path_buf();
        Ok((Cow::Owned(probes), Some(directory)))
    }
}
