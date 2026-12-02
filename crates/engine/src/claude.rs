//! The Claude driver keeps one stream-json process for a thread. If it must
//! stop that process, a later turn can resume the same harness session.

mod catalogue;
mod choice;
mod connection;
mod correlation;
mod error;
mod exchange;
#[cfg(feature = "snapshots")]
pub mod measure;
mod mode;
mod process;
mod protocol;
mod question;
mod task_completion;
mod translate;

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use avcode_events::{PermissionMode, StopReason, ThreadEvent};
use uuid::Uuid;

use crate::driver::{BoxFuture, DriverError, DriverSession, Prompt, Turn};
use crate::harness_process::{LaunchGuard, ProcessGroups};

use self::connection::{Connection, RoutedPrompt};
use self::error::Error;
use self::exchange::Exchange;
use self::mode::Mode;

/// An explicitly selected executable for the Claude driver.
#[derive(Clone)]
pub struct ClaudeConfig {
    executable: PathBuf,
    current_dir: Option<PathBuf>,
    environment: Option<Vec<(OsString, OsString)>>,
    launch: Option<LaunchGuard>,
    version: Option<String>,
}

impl std::fmt::Debug for ClaudeConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClaudeConfig")
            .field("executable", &self.executable)
            .field("current_dir", &self.current_dir)
            .finish_non_exhaustive()
    }
}

impl ClaudeConfig {
    /// Uses the given absolute executable path.
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
            current_dir: None,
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

    /// Records a configured folder for callers migrating to per-thread folders.
    /// Set the actual folder using `Command::StartThread`.
    pub fn current_dir(mut self, directory: impl Into<PathBuf>) -> Self {
        self.current_dir = Some(directory.into());
        self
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

#[derive(Debug)]
pub(crate) struct ClaudeSession {
    config: ClaudeConfig,
    directory: PathBuf,
    groups: ProcessGroups,
    connection: Option<Connection>,
    tool_server: Option<(crate::tool_server::Registration, tempfile::NamedTempFile)>,
    session: HarnessSession,
    interrupt_grace: Duration,
    reporter: Option<crate::catalogue::Reporter>,
    saved_log: Option<(crate::thread_store::ThreadStore, avcode_events::ThreadId)>,
}

#[derive(Debug)]
struct HarnessSession {
    id: String,
    saved: bool,
    reset_pending: bool,
    reasoning_reported: bool,
    history: translate::History,
}

impl HarnessSession {
    fn new(saved_id: Option<String>) -> Self {
        Self {
            saved: saved_id.is_some(),
            reset_pending: false,
            reasoning_reported: false,
            history: translate::History::default(),
            id: saved_id.unwrap_or_else(|| Uuid::new_v4().to_string()),
        }
    }
}

impl ClaudeSession {
    pub(crate) fn new(
        config: ClaudeConfig,
        directory: PathBuf,
        groups: ProcessGroups,
        cancel_grace: Duration,
        session_id: Option<String>,
    ) -> Result<Self, String> {
        if !config.executable.is_absolute() {
            return Err("the Claude driver's executable must be an absolute path".into());
        }
        if !directory.is_absolute() {
            return Err("the Claude driver requires an absolute working folder".into());
        }
        Ok(Self {
            config,
            directory,
            groups,
            connection: None,
            tool_server: None,
            session: HarnessSession::new(session_id),
            // Reserve the rest of the engine deadline for TERM and KILL.
            interrupt_grace: (cancel_grace / 2).min(Duration::from_secs(2)),
            reporter: None,
            saved_log: None,
        })
    }

    /// Reports the models Claude Code lists when it initializes.
    pub(crate) fn with_catalogue(mut self, reporter: crate::catalogue::Reporter) -> Self {
        self.reporter = Some(reporter);
        self
    }

    pub(crate) fn with_saved_log(
        mut self,
        store: crate::thread_store::ThreadStore,
        thread: avcode_events::ThreadId,
    ) -> Self {
        if self.session.saved {
            self.saved_log = Some((store, thread));
        }
        self
    }

    async fn restore_native_tasks(&mut self) {
        if let Some((store, thread)) = self.saved_log.take() {
            match store.recent_entries(thread, 256).await {
                Ok(entries) => self
                    .session
                    .history
                    .restore_tasks(entries, &self.session.id),
                Err(error) => log::debug!("Could not read the saved native task links: {error}"),
            }
        }
    }

    pub(crate) fn with_tool_server(
        mut self,
        registration: Option<crate::tool_server::Registration>,
    ) -> Self {
        self.tool_server = registration.and_then(|registration| {
            let config = registration.claude_file().ok()?;
            Some((registration, config))
        });
        self
    }

    async fn open(&self, mode: Mode) -> Result<Connection, Error> {
        let (process, reader) = process::spawn(
            &self.config,
            &self.directory,
            &self.groups,
            mode,
            (&self.session.id, self.session.saved),
            self.tool_server
                .as_ref()
                .map(|(registration, config)| (registration, config.path())),
        )?;
        if let Some((registration, _)) = &self.tool_server {
            registration.attach_process(&process);
        }
        let mut connection = Connection::new(
            process,
            reader,
            mode,
            self.session.id.clone(),
            self.tool_server
                .as_ref()
                .map(|(registration, _)| registration.name.clone()),
        );
        let reply = connection.initialize().await?;
        if let Some(reporter) = &self.reporter
            && let Some(catalogue) = catalogue::from_initialize(&reply)
        {
            reporter.report(catalogue);
        }
        Ok(connection)
    }

    async fn connect(&mut self, turn: &Turn) -> Result<Option<Connection>, Error> {
        let connection = tokio::select! {
            biased;
            () = turn.cancelled() => return Ok(None),
            opened = self.open_compatible(Mode(turn.permission_mode()), turn) => opened.map_err(Error::classify_startup)?,
        };
        if self.session.reset_pending {
            // Record the loss of history before replacing the durable id.
            turn.emit(ThreadEvent::HarnessSessionReset);
        }
        if !self.session.saved {
            turn.report_harness_session_id(self.session.id.clone())
                .await
                .map_err(Error::Saving)?;
            self.session.saved = true;
        }
        self.session.reset_pending = false;
        Ok(Some(connection))
    }

    async fn open_compatible(&mut self, mode: Mode, turn: &Turn) -> Result<Connection, Error> {
        let result = self.open(mode).await;
        if self.tool_server.is_some()
            && result
                .as_ref()
                .is_err_and(|error| error.tool_server_unsupported())
        {
            self.tool_server = None;
            turn.emit(ThreadEvent::ToolServerUnavailable);
            return self.open(mode).await;
        }
        result
    }

    async fn run(&mut self, prompt: Prompt, turn: Turn) -> Result<StopReason, Error> {
        if turn.is_cancelled() {
            return Ok(StopReason::Cancelled);
        }
        self.restore_native_tasks().await;
        let text = prompt.framed_text();
        // Take ownership from the session so dropping the turn future stops
        // its process group. Retry a cached connection only if no prompt
        // line reached the harness.
        if let Some(connection) = self.cached_connection(&turn) {
            let result = self.exchange(connection, &text, &turn, false).await;
            if !matches!(result, Err(Error::PromptNotSent(_))) {
                return result;
            }
        }
        let was_saved = self.session.saved;
        let result = self.run_on_new_process(&text, &turn).await;
        if was_saved && matches!(result, Err(Error::MissingResume)) {
            self.session = HarnessSession::new(None);
            self.session.reset_pending = true;
            return self.run_on_new_process(&text, &turn).await;
        }
        result
    }

    fn cached_connection(&mut self, turn: &Turn) -> Option<Connection> {
        let mut connection = self.connection.take()?;
        if !connection.is_closed() {
            return Some(connection);
        }
        for event in self.session.history.drain_late(&mut connection.late) {
            turn.emit(event);
        }
        for event in self
            .session
            .history
            .incomplete(avcode_events::NativeTimelineGapReason::DriverDisconnected)
        {
            turn.emit(event);
        }
        None
    }

    async fn run_on_new_process(&mut self, prompt: &str, turn: &Turn) -> Result<StopReason, Error> {
        let Some(connection) = self.connect(turn).await? else {
            return Ok(StopReason::Cancelled);
        };
        self.exchange(connection, prompt, turn, true).await
    }

    async fn exchange(
        &mut self,
        mut connection: Connection,
        prompt: &str,
        turn: &Turn,
        startup: bool,
    ) -> Result<StopReason, Error> {
        let id = Uuid::new_v4().to_string();
        let Some(frames) = prepare_prompt(
            &mut connection,
            turn,
            &id,
            startup,
            &mut self.session.reasoning_reported,
        )
        .await?
        else {
            connection.stop().await;
            return Ok(StopReason::Cancelled);
        };
        let mut history = std::mem::take(&mut self.session.history);
        if startup {
            history.reconnect();
        }
        for event in history.drain_late(&mut connection.late) {
            turn.emit(event);
        }
        let mut exchange = Exchange::new(
            &connection,
            turn,
            frames,
            history,
            &id,
            &mut self.session.id,
        )
        .with_tool_server(
            self.tool_server
                .as_ref()
                .map(|(registration, _)| registration.name.as_str()),
        );
        let (result, keep) = tokio::select! {
            biased;
            () = turn.cancelled() => {
                let confirmed = exchange.interrupt(&protocol::interrupt_id(&id), self.interrupt_grace).await;
                (Ok(StopReason::Cancelled), confirmed)
            }
            result = exchange.run(protocol::prompt(prompt, &id), startup) => {
                let kept = exchange.close_questions().await.is_ok();
                let keep = kept && matches!(result, Ok(_) | Err(Error::TurnFailed(_) | Error::PromptNotStarted));
                (result, keep)
            }
        };
        let started = exchange.started();
        self.session.history =
            exchange.finish(result.as_ref().copied().unwrap_or(StopReason::Failed));
        if keep {
            self.connection = Some(connection);
        } else {
            connection.stop().await;
            for event in self.session.history.drain_late(&mut connection.late) {
                turn.emit(event);
            }
        }
        if startup && !started {
            result.map_err(Error::classify_startup)
        } else {
            result
        }
    }
}

/// Passes the turn's model choice before the prompt. A process that cannot
/// take the request is stopped; one that refuses a value keeps running.
async fn apply_choice(
    connection: &mut Connection,
    turn: &Turn,
    startup: bool,
    reasoning_reported: &mut bool,
) -> Result<(), Error> {
    if startup && std::mem::take(reasoning_reported) {
        turn.emit(ThreadEvent::ReasoningLevelCleared);
    }
    match connection.apply_choice(turn.model_choice()).await {
        Ok(events) => {
            for event in events {
                match &event {
                    ThreadEvent::ReasoningLevelReported { .. } => *reasoning_reported = true,
                    ThreadEvent::ReasoningLevelCleared => *reasoning_reported = false,
                    _ => {}
                }
                turn.emit(event);
            }
            Ok(())
        }
        Err(error) => {
            connection.stop().await;
            Err(if startup {
                error.classify_startup()
            } else {
                Error::PromptNotSent(Box::new(error))
            })
        }
    }
}

async fn prepare_prompt(
    connection: &mut Connection,
    turn: &Turn,
    id: &str,
    startup: bool,
    reasoning_reported: &mut bool,
) -> Result<Option<RoutedPrompt>, Error> {
    apply_choice(connection, turn, startup, reasoning_reported).await?;
    route_prompt(connection, turn, id, startup).await
}

async fn route_prompt(
    connection: &Connection,
    turn: &Turn,
    id: &str,
    startup: bool,
) -> Result<Option<RoutedPrompt>, Error> {
    tokio::select! {
        biased;
        () = turn.cancelled() => Ok(None),
        frames = connection.route(id.to_owned()) => frames.map(Some).map_err(|error| {
            if startup {
                error.classify_startup()
            } else {
                Error::PromptNotSent(Box::new(error))
            }
        }),
    }
}

impl DriverSession for ClaudeSession {
    fn harness_update_needed(&self) -> bool {
        self.config
            .launch
            .as_ref()
            .is_some_and(LaunchGuard::update_needed)
    }

    fn next_native_events(&mut self) -> BoxFuture<'_, Vec<ThreadEvent>> {
        Box::pin(async move {
            let Some(connection) = self.connection.as_mut() else {
                return std::future::pending().await;
            };
            let frame = connection.late.next().await;
            if matches!(frame, crate::late_frames::Frame::Disconnected) {
                self.connection = None;
            }
            self.session.history.apply_late(frame)
        })
    }

    fn supported_permission_mode(&self, requested: PermissionMode) -> Option<PermissionMode> {
        Some(crate::thread_mode::known(requested))
    }

    fn apply_permission_mode(
        &mut self,
        requested: PermissionMode,
    ) -> BoxFuture<'_, Result<Option<PermissionMode>, DriverError>> {
        Box::pin(async move {
            let Some(connection) = self.connection.take().filter(|conn| !conn.is_closed()) else {
                return Ok(None);
            };
            let mode = Mode(requested);
            match connection.ensure_mode(mode).await {
                Ok(()) => {
                    self.connection = Some(connection);
                    Ok(None)
                }
                Err(Error::ModeNarrower(reported)) => {
                    self.connection = Some(connection);
                    Ok(Some(reported.0))
                }
                Err(Error::ModeRejected) if mode.0 == PermissionMode::AutoReview => {
                    self.connection = Some(connection);
                    Ok(Some(PermissionMode::AcceptEdits))
                }
                Err(error) => Err(error.into_driver_error()),
            }
        })
    }

    fn run_turn(
        &mut self,
        prompt: Prompt,
        turn: Turn,
    ) -> BoxFuture<'_, Result<StopReason, DriverError>> {
        Box::pin(async move {
            self.run(prompt, turn)
                .await
                .map_err(Error::into_driver_error)
        })
    }
}
