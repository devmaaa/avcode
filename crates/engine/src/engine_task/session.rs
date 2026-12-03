//! Chooses the working folder and opens a driver session without starting a harness.

use avcode_events::{DriverSpec, RejectionKind};
use avcode_storage::ThreadRecord;

use super::{EngineTask, Rejection};
use crate::acp::AcpSession;
use crate::claude::ClaudeSession;
use crate::codex::CodexSession;
use crate::driver::DriverSession;
use crate::scripted::ScriptedSession;
use crate::thread_folder::ThreadFolder;

impl EngineTask {
    pub(super) fn select_folder(
        driver: &DriverSpec,
        directory: Option<&str>,
    ) -> Result<ThreadFolder, Rejection> {
        ThreadFolder::select(driver, directory).map_err(|reason| {
            let kind = if directory.is_some() {
                RejectionKind::WorkingFolderUnusable
            } else {
                RejectionKind::WorkingFolderRequired
            };
            Rejection(kind, reason)
        })
    }

    pub(super) fn open_session(
        &mut self,
        record: &ThreadRecord,
    ) -> Result<Box<dyn DriverSession>, Rejection> {
        #[cfg(test)]
        if let Some(opens) = &self.config.test_session_opens {
            opens.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let driver = &record.info.driver;
        if let DriverSpec::Scripted { script } = driver {
            #[cfg(test)]
            if script == "lifecycle-test"
                && let Some(make_session) = &self.config.test_driver
            {
                return Ok(make_session());
            }
            let script = self.config.scripts.get(script).ok_or_else(|| {
                Rejection(RejectionKind::Other, format!("no script named {script:?}"))
            })?;
            return Ok(Box::new(
                ScriptedSession::new(script.clone(), self.config.script_delay_factor)
                    .with_catalogue(self.scripted_catalogue(record), self.reporter(record, None)),
            ));
        }
        if *driver == DriverSpec::Unknown {
            return Err(Rejection(
                RejectionKind::Other,
                "this thread's saved driver metadata is invalid or unsupported".into(),
            ));
        }
        let directory = record.working_directory.as_deref().ok_or_else(|| {
            Rejection(
                RejectionKind::WorkingFolderRequired,
                "a harness requires a working folder".into(),
            )
        })?;
        let groups = self.config.groups.with_thread(record.info.id.clone());
        let grace = self.config.cancel_grace;
        let saved = record.harness_session_id.clone();
        let tools = self.register_tool_server(record);
        let session: Box<dyn DriverSession> = match driver {
            DriverSpec::Claude => {
                let config = match &self.config.claude {
                    Some(config) => config.clone(),
                    None => self
                        .discovery
                        .claude_config()
                        .map_err(|error| Rejection(error.kind(), error.to_string()))?,
                };
                let reporter = self.reporter(record, config.declared_version());
                Box::new(
                    ClaudeSession::new(config, directory.into(), groups, grace, saved)
                        .map_err(not_ready)?
                        .with_saved_log(self.store.clone(), record.info.id.clone())
                        .with_tool_server(tools)
                        .with_catalogue(reporter),
                )
            }
            DriverSpec::Codex => {
                let config = match &self.config.codex {
                    Some(config) => config.clone(),
                    None => self
                        .discovery
                        .codex_config()
                        .map_err(|error| Rejection(error.kind(), error.to_string()))?,
                };
                let reporter = self.reporter(record, config.declared_version());
                Box::new(
                    CodexSession::new(config, directory, groups, grace, saved)
                        .map_err(not_ready)?
                        .with_tool_server(tools)
                        .with_catalogue(reporter),
                )
            }
            DriverSpec::Antigravity => {
                let config = match &self.config.antigravity {
                    Some(config) => config.clone(),
                    None => self.discovery.antigravity_config().map_err(not_ready)?,
                };
                let reporter = self.reporter(record, config.declared_version());
                Box::new(
                    AcpSession::new(config, directory.into(), groups, grace, saved)
                        .map_err(not_ready)?
                        .with_tool_server(tools)
                        .with_catalogue(reporter),
                )
            }
            DriverSpec::Scripted { .. } | DriverSpec::Unknown => {
                return Err(Rejection(
                    RejectionKind::Other,
                    "unknown harness driver".into(),
                ));
            }
        };
        Ok(session)
    }
}

fn not_ready(reason: String) -> Rejection {
    Rejection(RejectionKind::HarnessNotReady, reason)
}
