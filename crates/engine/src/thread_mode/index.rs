//! The engine's subscriptions to the effective modes of ancestor threads.

use std::collections::{HashMap, HashSet};

use avcode_events::{PermissionMode, ThreadId};
use tokio::sync::watch;

use crate::thread_log::LogError;
use crate::thread_store::ThreadStore;

use super::known;

pub(crate) struct ModeIndex {
    modes: HashMap<ThreadId, watch::Sender<PermissionMode>>,
    pub(crate) changed: watch::Sender<()>,
}

impl Default for ModeIndex {
    fn default() -> Self {
        Self {
            modes: HashMap::new(),
            changed: watch::Sender::new(()),
        }
    }
}

impl ModeIndex {
    pub(crate) fn remove(&mut self, id: &ThreadId) {
        self.modes.remove(id);
    }

    pub(crate) fn channel(
        &mut self,
        id: ThreadId,
        mode: PermissionMode,
    ) -> watch::Sender<PermissionMode> {
        self.modes
            .entry(id)
            .or_insert_with(|| watch::Sender::new(known(mode)))
            .clone()
    }

    pub(crate) async fn ancestors(
        &mut self,
        store: &ThreadStore,
        mut parent: Option<ThreadId>,
    ) -> Result<Vec<watch::Receiver<PermissionMode>>, LogError> {
        let mut ancestors = Vec::new();
        let mut visited = HashSet::new();
        while let Some(id) = parent {
            if !visited.insert(id.clone()) {
                return Err(LogError::new("the thread tree contains a parent cycle"));
            }
            let record = store.thread(&id).await?;
            ancestors.push(self.channel(id, record.permission_mode).subscribe());
            parent = record.info.parent;
        }
        Ok(ancestors)
    }

    /// A mode already narrowed in memory can outlive its thread task.
    pub(crate) fn narrow(
        &self,
        own: &watch::Sender<PermissionMode>,
        limit: PermissionMode,
    ) -> PermissionMode {
        if own.send_if_modified(|mode| {
            if *mode <= limit {
                return false;
            }
            *mode = limit;
            true
        }) {
            self.changed.send_replace(());
        }
        *own.borrow()
    }
}
