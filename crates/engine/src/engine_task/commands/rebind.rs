//! Changes a saved thread's folder after its subtree has gone idle.

use std::path::Path;

use avcode_events::{RejectionKind, ThreadEvent, ThreadId};

use crate::thread_log::recording::ThreadLogRecorder;
use crate::thread_task::ThreadAction;

use super::{EngineTask, Rejection};

impl EngineTask {
    pub(super) async fn rebind_working_folder(
        &mut self,
        thread: &ThreadId,
        working_directory: &str,
    ) -> Result<(), Rejection> {
        let path = Path::new(working_directory);
        if !path.is_absolute() || path.read_dir().is_err() {
            return Err(Rejection(
                RejectionKind::WorkingFolderUnusable,
                "Choose an absolute, readable working folder for this thread.".into(),
            ));
        }
        let subtree = self.store.subtree(thread).await?;
        self.fence(&subtree).await;
        for id in subtree {
            if self.store.thread(&id).await?.projection.has_live_turn() {
                return Err(Rejection(
                    RejectionKind::SubtreeTurnRunning,
                    "Stop the turns in this subtree before changing its working folder.".into(),
                ));
            }
        }
        if let Some(inbox) = self.threads.get_mut(thread).and_then(Option::take) {
            let _ = inbox.send(ThreadAction::Retire.into());
            inbox.closed().await;
        }
        let record = self.store.thread(thread).await?;
        let (mut log, _, _) =
            ThreadLogRecorder::open(&record, self.store.clone(), self.events.clone()).await?;
        log.record_batch(vec![
            ThreadEvent::WorkingFolderRebound {
                working_directory: working_directory.to_owned(),
            },
            ThreadEvent::HarnessSessionReset,
        ])
        .await?;
        Ok(())
    }
}
