//! Verifies the startup mode and configuration before writing the prompt.

use avcode_events::{PermissionMode, ThreadEvent};

use super::{Error, Exchange, Frame};

impl Exchange<'_> {
    pub(super) async fn before_prompt(&mut self, startup: bool) -> Result<(), Error> {
        let confirmed = self.check_queued_modes().await?;
        match self.sync_mode(startup && !confirmed).await {
            Err(Error::ModeRejected)
                if !startup && self.turn.permission_mode() == PermissionMode::FullAccess =>
            {
                // Claude may require bypass to be enabled at launch. No prompt
                // was sent, so a new process can resume with the explicit flag.
                return Err(Error::PromptNotSent(Box::new(Error::ModeRejected)));
            }
            result => result?,
        }
        self.check_queued_modes().await?;
        Ok(())
    }

    async fn check_queued_modes(&mut self) -> Result<bool, Error> {
        let mut confirmed = false;
        while let Some(frame) = self
            .queued
            .pop_front()
            .or_else(|| self.route.frames.try_recv().ok())
        {
            match frame {
                Frame::InitialMode(reported) => {
                    self.initial_mode(reported).await?;
                    confirmed = true;
                }
                Frame::ReportedMode(reported) => self.reported_mode(reported).await?,
                Frame::SessionChanged(id) => self.save_session(id).await?,
                Frame::SettingsNotApplied(scope) => return Err(Error::SettingsNotApplied(scope)),
                Frame::SessionNotice(text) => self
                    .turn
                    .emit(ThreadEvent::EngineNotice { text: text.into() }),
                Frame::McpUnavailable => self.turn.emit(ThreadEvent::ToolServerUnavailable),
                other => {
                    self.queued.push_front(other);
                    break;
                }
            }
        }
        Ok(confirmed)
    }
}
