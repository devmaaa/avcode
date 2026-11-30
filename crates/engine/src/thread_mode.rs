//! A thread's effective permission mode and changes waiting for its next turn.

pub(crate) mod index;

use avcode_events::{
    PermissionMode, PermissionModeCause, RejectionKind, ThreadEvent, ThreadLogEntry,
};
use tokio::sync::watch;

use crate::driver::DriverSession;
use crate::permissions::{PendingPermissions, ThreadGrants};
use crate::thread_folder::ThreadFolder;
use crate::thread_log::LogError;
use crate::thread_log::recording::ThreadLogRecorder;

pub(crate) struct ThreadMode {
    pub(crate) folder: ThreadFolder,
    pub(crate) grants: ThreadGrants,
    pub(crate) supported: SessionModes,
    own: watch::Sender<PermissionMode>,
    ancestors: Vec<watch::Receiver<PermissionMode>>,
    tree_changed: watch::Sender<()>,
    pending: Option<PermissionMode>,
}

pub(crate) struct SessionModes([Option<PermissionMode>; PermissionMode::ALL.len()]);

impl SessionModes {
    pub(crate) fn read(session: &dyn DriverSession) -> Self {
        Self(PermissionMode::ALL.map(|requested| {
            session
                .supported_permission_mode(requested)
                .map(known)
                .filter(|effective| *effective <= requested)
        }))
    }

    pub(crate) fn resolve(&self, requested: PermissionMode) -> Option<PermissionMode> {
        let index = PermissionMode::ALL
            .iter()
            .position(|&mode| mode == known(requested))?;
        self.0[index]
    }
}

impl ThreadMode {
    pub(crate) fn new(
        own: watch::Sender<PermissionMode>,
        ancestors: Vec<watch::Receiver<PermissionMode>>,
        tree_changed: watch::Sender<()>,
        folder: ThreadFolder,
        entries: &[ThreadLogEntry],
        supported: SessionModes,
    ) -> Self {
        Self {
            own,
            ancestors,
            tree_changed,
            folder,
            grants: ThreadGrants::from_log(entries),
            supported,
            pending: waiting_from_log(entries),
        }
    }

    pub(crate) fn updates(&self) -> watch::Receiver<PermissionMode> {
        self.own.subscribe()
    }

    pub(crate) fn tree_changes(&self) -> watch::Receiver<()> {
        self.tree_changed.subscribe()
    }

    pub(crate) fn effective(&self) -> PermissionMode {
        *self.own.borrow()
    }

    pub(crate) fn limit(&self) -> PermissionMode {
        parent_limit(&self.ancestors)
    }

    pub(crate) fn has_parent(&self) -> bool {
        !self.ancestors.is_empty()
    }

    pub(crate) async fn set(
        &mut self,
        log: &mut ThreadLogRecorder,
        requested: PermissionMode,
        permissions: Option<&mut PendingPermissions>,
    ) -> Result<(), LogError> {
        let previous = self.pending.take();
        let current = self.effective();
        let Some(effective) = self.supported.resolve(known(requested).min(self.limit())) else {
            if previous.is_some() {
                self.commit(log, current, current, PermissionModeCause::Person, None)
                    .await?;
            }
            reject_unsupported(log, requested).await;
            return Ok(());
        };
        if effective > current {
            log.record(ThreadEvent::PermissionModeWaiting { requested })
                .await?;
            self.pending = Some(requested);
        } else {
            self.commit(
                log,
                requested,
                effective,
                PermissionModeCause::Person,
                permissions,
            )
            .await?;
        }
        Ok(())
    }

    pub(crate) async fn prepare(&mut self, log: &mut ThreadLogRecorder) -> Result<bool, LogError> {
        let pending = self.pending.take();
        let current = self.effective();
        let requested = pending.unwrap_or(current);
        let Some(effective) = self.supported.resolve(known(requested).min(self.limit())) else {
            if pending.is_some() {
                self.commit(log, current, current, PermissionModeCause::Person, None)
                    .await?;
            }
            reject_unsupported(log, requested).await;
            return Ok(false);
        };
        if effective != current || pending.is_some() {
            self.commit(log, requested, effective, PermissionModeCause::Person, None)
                .await?;
        }
        Ok(true)
    }

    pub(crate) async fn clamp_to_parent(
        &mut self,
        log: &mut ThreadLogRecorder,
        permissions: Option<&mut PendingPermissions>,
    ) -> Result<(), LogError> {
        let current = self.effective();
        let limit = self.limit();
        if current > limit {
            let supported = self.supported.resolve(limit);
            let effective = supported.unwrap_or(limit);
            let permissions = permissions.filter(|_| supported.is_some());
            self.commit(
                log,
                current,
                effective,
                PermissionModeCause::Parent,
                permissions,
            )
            .await?;
        }
        Ok(())
    }

    pub(crate) async fn reported(
        &mut self,
        log: &mut ThreadLogRecorder,
        requested: PermissionMode,
        proposed: PermissionMode,
        permissions: Option<&mut PendingPermissions>,
    ) -> Result<PermissionMode, LogError> {
        let cap = self.effective().min(self.limit());
        let target = known(proposed).min(known(requested)).min(cap);
        let supported = self.supported.resolve(target);
        let effective = supported.unwrap_or(target);
        let permissions = permissions.filter(|_| supported.is_some());
        self.commit(
            log,
            requested,
            effective,
            PermissionModeCause::Harness,
            permissions,
        )
        .await?;
        Ok(effective)
    }

    async fn commit(
        &mut self,
        log: &mut ThreadLogRecorder,
        requested: PermissionMode,
        effective: PermissionMode,
        cause: PermissionModeCause,
        permissions: Option<&mut PendingPermissions>,
    ) -> Result<(), LogError> {
        self.pending = None;
        // A failed save stops this thread. Its descendants still need the
        // narrower limit, including children opened while the save is pending.
        if effective < self.effective() {
            self.set_effective(effective);
        }
        let change = ThreadEvent::PermissionModeChanged {
            requested,
            effective,
            cause,
        };
        if let Some(permissions) = permissions {
            // Mode changes during a turn can only narrow. The watch already
            // carries the mode used to decide these answers.
            permissions.apply_policy(log, self, Some(change)).await?;
        } else {
            log.record(change).await?;
            self.set_effective(effective);
        }
        Ok(())
    }

    fn set_effective(&self, effective: PermissionMode) {
        let changed = self.own.send_if_modified(|current| {
            let changed = *current != effective;
            *current = effective;
            changed
        });
        if changed {
            self.tree_changed.send_replace(());
        }
    }
}

pub(crate) fn parent_limit(ancestors: &[watch::Receiver<PermissionMode>]) -> PermissionMode {
    ancestors
        .iter()
        .map(|mode| known(*mode.borrow()))
        .min()
        .unwrap_or(PermissionMode::FullAccess)
}

pub(crate) fn from_log(entries: &[ThreadLogEntry]) -> PermissionMode {
    entries
        .iter()
        .rev()
        .find_map(|entry| match entry.event {
            ThreadEvent::PermissionModeChanged { effective, .. } => Some(known(effective)),
            _ => None,
        })
        .unwrap_or_default()
}

fn waiting_from_log(entries: &[ThreadLogEntry]) -> Option<PermissionMode> {
    entries
        .iter()
        .rev()
        .find_map(|entry| match entry.event {
            ThreadEvent::PermissionModeWaiting { requested } => Some(Some(known(requested))),
            ThreadEvent::PermissionModeChanged { .. } => Some(None),
            _ => None,
        })
        .flatten()
}

pub(crate) fn known(mode: PermissionMode) -> PermissionMode {
    match mode {
        PermissionMode::Unknown => PermissionMode::ReadOnly,
        mode => mode,
    }
}

pub(crate) fn unsupported(mode: PermissionMode) -> String {
    format!("This driver cannot run {mode:?} or a narrower permission mode.")
}

async fn reject_unsupported(log: &ThreadLogRecorder, mode: PermissionMode) {
    log.reject(RejectionKind::PermissionModeUnsupported, &unsupported(mode))
        .await;
}
