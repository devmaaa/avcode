//! Codex app-server driver. Each thread owns a process and a saved Codex id.

mod approval;
mod async_questions;
mod catalogue;
mod choice;
mod connection;
pub mod diagnostic;
mod error;
mod exchange;
mod late;
mod protocol;
mod question;
mod receipt_history;
mod settings;
mod startup;
mod translate;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use avcode_events::{PermissionMode, StopReason, ThreadEvent};

use crate::driver::{BoxFuture, DriverError, DriverSession, IdleOutput, Prompt, Turn};
use crate::harness_process::{LaunchGuard, ProcessGroups};

use self::connection::{Connection, Frames};
use self::error::Error;
use self::settings::Settings;

/// An explicitly selected executable for the Codex driver.
#[derive(Clone)]
pub struct CodexConfig {
    executable: PathBuf,
    environment: Option<Vec<(OsString, OsString)>>,
    launch: Option<LaunchGuard>,
    version: Option<String>,
}

impl std::fmt::Debug for CodexConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodexConfig")
            .field("executable", &self.executable)
            .finish_non_exhaustive()
    }
}

impl CodexConfig {
    /// Uses the given absolute executable path.
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
            environment: None,
            launch: None,
            version: None,
        }
    }

    /// Declares the release of this explicitly selected executable. The
    /// engine then keeps the harness catalogue it reports under that release
    /// and asks for one when it holds none. Discovery supplies the release
    /// of a discovered executable.
    pub fn harness_version(mut self, version: impl Into<String>) -> Self {
        self.version = Some(version.into());
        self
    }

    pub(crate) fn declared_version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    #[cfg(test)]
    fn environment(mut self, variables: Vec<(OsString, OsString)>) -> Self {
        self.environment = Some(variables);
        self
    }

    pub(crate) fn discovered(mut self, launch: LaunchGuard) -> Self {
        self.launch = Some(launch);
        self
    }
}

pub(crate) struct CodexSession {
    config: CodexConfig,
    cwd: String,
    groups: ProcessGroups,
    connection: Option<(Connection, PermissionMode)>,
    tool_server: Option<crate::tool_server::Registration>,
    harness_session_id: Option<String>,
    interrupt_grace: Duration,
    reporter: Option<crate::catalogue::Reporter>,
    closed_async: Option<Vec<ThreadEvent>>,
}

impl CodexSession {
    pub(crate) fn new(
        config: CodexConfig,
        directory: &str,
        groups: ProcessGroups,
        cancel_grace: Duration,
        harness_session_id: Option<String>,
    ) -> Result<Self, String> {
        if !config.executable.is_absolute() {
            return Err("the Codex driver's executable must be an absolute path".into());
        }
        if !Path::new(directory).is_absolute() {
            return Err("the Codex driver requires an absolute working folder".into());
        }
        Ok(Self {
            config,
            cwd: directory.to_owned(),
            groups,
            connection: None,
            tool_server: None,
            harness_session_id,
            interrupt_grace: (cancel_grace / 2).min(Duration::from_secs(2)),
            reporter: None,
            closed_async: None,
        })
    }

    /// Lists the models through `model/list` when the engine wants the
    /// catalogue, and reports them.
    pub(crate) fn with_catalogue(mut self, reporter: crate::catalogue::Reporter) -> Self {
        self.reporter = Some(reporter);
        self
    }

    async fn list_models(&self, connection: &mut Connection, frames: &mut Frames, turn: &Turn) {
        let Some(reporter) = self.reporter.as_ref() else {
            return;
        };
        connection.choices.catalogue(reporter.known().cloned());
        if !reporter.wanted() {
            return;
        }
        let mut pages = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut cursor = None;
        let mut complete = false;
        while pages.len() < catalogue::MAX_PAGES {
            let params = protocol::list_models(cursor.as_deref());
            let request = exchange::request(connection, frames, turn, "model/list", params);
            let Ok(page) = request.await else {
                log::debug!("Codex model catalogue ended before the next page");
                break;
            };
            if !page["data"].is_array()
                || !(page["nextCursor"].is_null() || page["nextCursor"].is_string())
            {
                log::debug!("Codex returned an invalid model catalogue page");
                break;
            }
            cursor = catalogue::next_cursor(&page).map(str::to_owned);
            complete = cursor.is_none();
            pages.push(page);
            if cursor
                .as_ref()
                .is_none_or(|cursor| !seen.insert(cursor.clone()))
            {
                break;
            }
        }
        if let Some(catalogue) = catalogue::from_pages(&pages).map(crate::catalogue::bound) {
            if complete
                || reporter
                    .known()
                    .is_none_or(|known| known.models.len() <= catalogue.models.len())
            {
                connection.choices.catalogue(Some(catalogue.clone()));
            }
            reporter.report_scan(catalogue, complete);
        }
    }

    pub(crate) fn with_tool_server(
        mut self,
        registration: Option<crate::tool_server::Registration>,
    ) -> Self {
        self.tool_server = registration;
        self
    }

    async fn connect(
        &mut self,
        turn: &Turn,
        settings: Settings,
    ) -> Result<(Connection, Frames), Error> {
        let mut connection = Connection::spawn(&self.config, Path::new(&self.cwd), &self.groups)?;
        if let Some(registration) = &self.tool_server {
            registration.attach_process(&connection.process);
        }
        let mut frames = connection.attach().await?;
        let initialized = exchange::request(
            &mut connection,
            &mut frames,
            turn,
            "initialize",
            protocol::initialize(),
        )
        .await?;
        protocol::require_turn_identity(&initialized)?;
        connection.send(protocol::initialized()).await?;
        self.list_models(&mut connection, &mut frames, turn).await;
        let (id, reset) = self
            .open_compatible(&mut connection, &mut frames, settings, turn)
            .await?;
        if reset {
            turn.emit(ThreadEvent::HarnessSessionReset);
        } else if self.harness_session_id.as_deref() == Some(&id) {
            receipt_history::reconcile(&mut connection, &mut frames, turn, &id).await;
        }
        turn.report_harness_session_id(id.clone())
            .await
            .map_err(Error::Saving)?;
        self.harness_session_id = Some(id);
        Ok((connection, frames))
    }

    async fn open_compatible(
        &mut self,
        connection: &mut Connection,
        frames: &mut Frames,
        settings: Settings,
        turn: &Turn,
    ) -> Result<(String, bool), Error> {
        let result = self.open_thread(connection, frames, settings, turn).await;
        if self.tool_server.is_some() && matches!(result, Err(Error::ToolServerUnsupported)) {
            self.tool_server = None;
            turn.emit(ThreadEvent::ToolServerUnavailable);
            return self.open_thread(connection, frames, settings, turn).await;
        }
        result
    }

    async fn open_thread(
        &self,
        connection: &mut Connection,
        frames: &mut Frames,
        settings: Settings,
        turn: &Turn,
    ) -> Result<(String, bool), Error> {
        if let Some(saved) = self.harness_session_id.as_deref() {
            let params = self.thread_params(settings, Some(saved));
            match exchange::request(connection, frames, turn, "thread/resume", params).await {
                Ok(result) => {
                    let id = settings.thread_id(&result, "thread/resume", &self.cwd)?;
                    report_open(connection, &result, turn);
                    return if id == saved {
                        Ok((id, false))
                    } else {
                        Err(Error::Protocol("thread/resume"))
                    };
                }
                Err(error) if error.missing_thread() => {}
                Err(error) => return Err(error),
            }
        }
        let params = self.thread_params(settings, None);
        let result = exchange::request(connection, frames, turn, "thread/start", params).await?;
        let id = settings.thread_id(&result, "thread/start", &self.cwd)?;
        connection.choices.fresh(&result);
        report_open(connection, &result, turn);
        Ok((id, self.harness_session_id.is_some()))
    }

    fn thread_params(&self, settings: Settings, resume: Option<&str>) -> serde_json::Value {
        let mut params = protocol::thread_params(&self.cwd, settings, resume);
        if let Some(registration) = &self.tool_server {
            let mut server = registration.stdio();
            // The application handles the permission request without a deadline.
            server["tool_timeout_sec"] = 86_400.into();
            params["config"][format!("mcp_servers.{}", registration.name)] = server;
        }
        params
    }

    async fn run(&mut self, prompt: Prompt, turn: Turn) -> Result<StopReason, Error> {
        if turn.is_cancelled() {
            turn.prompt_not_written();
            return Ok(StopReason::Cancelled);
        }
        if matches!(
            prompt.origin,
            Some(avcode_events::EngineMessageSource::AsyncQuestionAnswer)
        ) {
            let Some((connection, mode)) = self.cached_connection(&turn) else {
                turn.prompt_not_written();
                return Err(Error::ReaderStopped);
            };
            return self.exchange(connection, None, mode, &prompt, &turn).await;
        }
        // Taking the connection also makes an externally dropped turn future
        // stop the process group instead of reusing an unconfirmed turn.
        if let Some((connection, mode)) = self.cached_connection(&turn) {
            let result = self.exchange(connection, None, mode, &prompt, &turn).await;
            match result {
                Err(Error::Unsent(_)) => {}
                Err(Error::ModeRefused(method)) => {
                    report_fallback(&turn, turn.permission_mode(), method).await?;
                }
                result => return result,
            }
        }
        self.connect_and_run(&prompt, &turn).await
    }

    fn cached_connection(&mut self, turn: &Turn) -> Option<(Connection, PermissionMode)> {
        let (mut connection, mode) = self.connection.take()?;
        if !connection.is_closed()
            && Settings::for_mode(mode) == Settings::for_mode(turn.permission_mode())
        {
            return Some((connection, mode));
        }
        connection.close_reports(turn);
        for event in connection
            .retired
            .gaps(avcode_events::NativeTimelineGapReason::DriverDisconnected)
        {
            turn.emit(event);
        }
        None
    }

    async fn connect_and_run(&mut self, prompt: &Prompt, turn: &Turn) -> Result<StopReason, Error> {
        let mut modes = turn.permission_mode_updates();
        loop {
            let mode = turn.permission_mode();
            let result = tokio::select! {
                biased;
                () = turn.cancelled() => return Ok(StopReason::Cancelled),
                _ = modes.wait_for(|current| *current < mode) => return Ok(StopReason::Cancelled),
                result = self.connect(turn, Settings::for_mode(mode)) => result,
            };
            let result = match result {
                Ok((connection, frames)) => {
                    self.exchange(connection, Some(frames), mode, prompt, turn)
                        .await
                }
                Err(error) => Err(error),
            };
            match result {
                Err(Error::ModeRefused(method)) => report_fallback(turn, mode, method).await?,
                Err(Error::RecoverMode(effective)) => {
                    turn.report_permission_fallback(mode, effective)
                        .await
                        .map_err(Error::Saving)?;
                }
                result => return result,
            }
        }
    }

    async fn exchange(
        &mut self,
        mut connection: Connection,
        starting_frames: Option<Frames>,
        previous_mode: PermissionMode,
        prompt: &Prompt,
        turn: &Turn,
    ) -> Result<StopReason, Error> {
        let thread = self
            .harness_session_id
            .as_deref()
            .ok_or(Error::Protocol("thread creation"))?;
        connection.drain_late(turn);
        let frames = match starting_frames {
            Some(frames) => frames,
            None => match connection.attach().await {
                Ok(frames) => frames,
                Err(error) => {
                    turn.prompt_not_written();
                    connection.close_reports(turn);
                    return Err(Error::Unsent(Box::new(error)));
                }
            },
        };
        if turn.is_cancelled() {
            turn.prompt_not_written();
            if turn.permission_mode() >= previous_mode {
                self.connection = Some((connection, previous_mode));
            } else {
                connection.close_reports(turn);
            }
            return Ok(StopReason::Cancelled);
        }
        let mode = turn.permission_mode();
        let root = uuid::Uuid::new_v4().to_string();
        let mut params = protocol::start_turn(
            thread,
            &root,
            &prompt.framed_text(),
            &self.cwd,
            Settings::for_mode(mode),
        );
        match &prompt.origin {
            Some(avcode_events::EngineMessageSource::DelegationResults { wake, .. }) => {
                protocol::set_client_input(&mut params, &wake.0);
            }
            Some(avcode_events::EngineMessageSource::AsyncQuestionAnswer) => {
                protocol::set_client_input(&mut params, &root);
            }
            _ => {}
        }
        if let Some(refusal) = connection.choices.prepare(&mut params, turn.model_choice()) {
            turn.emit(refusal);
        }
        let outcome = exchange::run(
            &mut connection,
            turn,
            frames,
            thread,
            params,
            exchange::TurnLimits {
                mode,
                interrupt_grace: self.interrupt_grace,
                cwd: &self.cwd,
                tool_server: self.tool_server.as_ref().map(|server| server.name.as_str()),
            },
        )
        .await;
        if outcome.keep_connection {
            self.connection = Some((connection, mode));
        } else {
            connection.close_reports(turn);
            connection.stop().await;
        }
        outcome.result
    }
}

/// Records the model and effort Codex reports for an opened thread.
fn report_open(connection: &mut Connection, result: &serde_json::Value, turn: &Turn) {
    for event in connection
        .reported
        .observe(&result["model"], &result["reasoningEffort"])
    {
        turn.emit(event);
    }
}

async fn report_fallback(
    turn: &Turn,
    mode: PermissionMode,
    method: &'static str,
) -> Result<(), Error> {
    let narrower = match mode {
        PermissionMode::FullAccess => PermissionMode::AutoReview,
        PermissionMode::AutoReview => PermissionMode::Ask,
        PermissionMode::AcceptEdits | PermissionMode::Ask => PermissionMode::ReadOnly,
        _ => return Err(Error::ModeRefused(method)),
    };
    turn.report_permission_fallback(mode, narrower)
        .await
        .map_err(Error::Saving)?;
    Ok(())
}

impl DriverSession for CodexSession {
    fn harness_update_needed(&self) -> bool {
        self.config
            .launch
            .as_ref()
            .is_some_and(LaunchGuard::update_needed)
    }

    fn next_idle(&mut self) -> BoxFuture<'_, IdleOutput> {
        Box::pin(async move {
            if let Some(closed) = self.closed_async.take() {
                return IdleOutput::SessionClosed(closed);
            }
            let Some((connection, _)) = self.connection.as_mut() else {
                return std::future::pending().await;
            };
            tokio::select! {
                biased;
                frame = connection.late.next() => {
                    let closed = matches!(frame, crate::late_frames::Frame::Disconnected)
                        || late::thread_closed(&frame, self.harness_session_id.as_deref());
                    if let Some(offer) = connection.late_async_offer(&frame) {
                        return offer.into_idle();
                    }
                    let mut events = connection.retired.apply(frame);
                    if closed {
                        events.extend(connection.async_questions.close());
                        self.connection = None;
                        IdleOutput::SessionClosed(events)
                    } else {
                        IdleOutput::Events(events)
                    }
                }
                reply = connection.async_questions.next() => {
                    if reply.dismissed {
                        IdleOutput::Events(vec![ThreadEvent::EngineNotice {
                            text: "The dismissal was saved. Codex had no running turn to receive it.".into(),
                        }])
                    } else {
                        IdleOutput::AsyncAnswer(reply.prompt())
                    }
                }
            }
        })
    }

    fn supported_permission_mode(&self, requested: PermissionMode) -> Option<PermissionMode> {
        Some(if requested == PermissionMode::Unknown {
            PermissionMode::ReadOnly
        } else {
            requested
        })
    }

    fn apply_permission_mode(
        &mut self,
        mode: PermissionMode,
    ) -> BoxFuture<'_, Result<Option<PermissionMode>, DriverError>> {
        Box::pin(async move {
            if self
                .connection
                .as_ref()
                .is_some_and(|(_, applied)| mode < *applied)
                && let Some((mut connection, _)) = self.connection.take()
            {
                let mut events = connection.async_questions.close();
                events.extend(connection.retired.settle_background());
                self.closed_async = Some(events);
                connection.stop().await;
            }
            Ok(None)
        })
    }

    fn run_turn(
        &mut self,
        prompt: Prompt,
        turn: Turn,
    ) -> BoxFuture<'_, Result<StopReason, DriverError>> {
        Box::pin(async move {
            match self.run(prompt, turn).await {
                Err(Error::Rpc { failure, .. }) if failure.stop_reason() != StopReason::Failed => {
                    Ok(failure.stop_reason())
                }
                result => result.map_err(Error::into_driver_error),
            }
        })
    }
}

#[cfg(all(test, unix))]
mod tests;
