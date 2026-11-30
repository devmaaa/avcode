//! The latest discovered executable and environment for one harness.

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use avcode_discovery::{ExecutableIdentity, LaunchFailure};

type Variables = Vec<(OsString, OsString)>;

#[derive(Clone, Debug)]
pub(crate) struct LaunchGuard(Arc<RwLock<Result<Arc<LaunchPlan>, LaunchFailure>>>);

pub(crate) struct LaunchPlan {
    pub(crate) executable: PathBuf,
    pub(crate) variables: Variables,
    identity: ExecutableIdentity,
    stale: AtomicBool,
}

impl fmt::Debug for LaunchPlan {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("LaunchPlan").finish_non_exhaustive()
    }
}

impl Default for LaunchGuard {
    fn default() -> Self {
        Self(Arc::new(RwLock::new(Err(LaunchFailure::DiscoveryRequired))))
    }
}

impl LaunchGuard {
    pub(crate) fn update_needed(&self) -> bool {
        matches!(self.current(), Err(LaunchFailure::UpdateNeeded))
    }

    pub(crate) fn replace(&self, plan: LaunchPlan) {
        self.set(Ok(Arc::new(plan)));
    }

    pub(crate) fn unavailable(&self, failure: LaunchFailure) {
        self.set(Err(failure));
    }

    fn set(&self, next: Result<Arc<LaunchPlan>, LaunchFailure>) {
        let mut current = self
            .0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Ok(previous) = current.as_ref() {
            previous.stale.store(true, Ordering::Release);
        }
        *current = next;
    }

    pub(crate) fn current(&self) -> Result<Arc<LaunchPlan>, LaunchFailure> {
        let guard = self
            .0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.clone()
    }

    /// Serialize selecting and spawning with accepting a new discovery result.
    pub(super) fn with_current<T>(
        &self,
        selected: &Path,
        action: impl FnOnce(&LaunchPlan) -> T,
    ) -> Result<T, LaunchFailure> {
        let guard = self
            .0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let plan = guard.as_ref().map_err(|failure| *failure)?;
        if plan.executable != selected {
            log::debug!("discovery selected a different installation than this driver session");
            return Err(LaunchFailure::SelectionChanged);
        }
        Ok(action(plan))
    }
}

impl LaunchPlan {
    pub(crate) fn new(
        executable: PathBuf,
        identity: ExecutableIdentity,
        variables: Variables,
    ) -> Self {
        Self {
            executable,
            identity,
            variables,
            stale: AtomicBool::new(false),
        }
    }

    pub(crate) fn verify(&self, executable: &Path) -> Result<(), LaunchFailure> {
        if self.stale.load(Ordering::Acquire)
            || executable != self.executable
            || !self.identity.matches(executable)
        {
            self.stale.store(true, Ordering::Release);
            Err(LaunchFailure::ExecutableChanged)
        } else {
            Ok(())
        }
    }
}
