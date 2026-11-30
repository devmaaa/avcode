//! Applies a narrower permission mode to a driver between turns.

use avcode_events::{PermissionMode, RejectionKind};

use crate::thread_log::LogError;

use super::ThreadTask;

impl ThreadTask {
    pub(super) async fn sync_idle_mode(
        &mut self,
        previous: PermissionMode,
    ) -> Result<bool, LogError> {
        let mode = self.mode.effective();
        if mode == previous {
            return Ok(true);
        }
        if self.mode.supported.resolve(mode).is_none() {
            return Ok(false);
        }
        self.apply_idle_mode(mode).await
    }

    async fn apply_idle_mode(&mut self, mode: PermissionMode) -> Result<bool, LogError> {
        let Some(session) = self.session.as_mut() else {
            return Ok(false);
        };
        let error = match session.apply_permission_mode(mode).await {
            Ok(None) => return Ok(true),
            Err(error) => error.to_string(),
            Ok(Some(proposed)) if proposed < mode => {
                let effective = self
                    .mode
                    .reported(&mut self.log, mode, proposed, None)
                    .await?;
                match session.apply_permission_mode(effective).await {
                    Ok(None) => return Ok(true),
                    Ok(Some(_)) => "the harness declined its fallback mode".into(),
                    Err(error) => error.to_string(),
                }
            }
            Ok(Some(_)) => "the harness proposed an invalid fallback mode".into(),
        };
        self.log
            .reject(RejectionKind::PermissionModeUnsupported, &error)
            .await;
        Ok(false)
    }
}
