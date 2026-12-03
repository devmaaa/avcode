//! avcode without its interface.
//!
//! [`start`] brings the engine up on its own Tokio runtime (ADR 0007) and
//! returns an [`Engine`] to send [`Command`]s with and the [`EngineEvents`]
//! that come back. Nothing else crosses the boundary: no callbacks, no shared
//! state, nothing that could not cross a socket. The engine has no interface
//! and never depends on one (ADR 0005).
//!
//! Inside, an engine task owns the thread tree and routes commands by thread
//! id to one task per thread. A thread task owns that thread's log and its
//! driver session, numbers every thread event, appends it to the log and only
//! then publishes it.

mod acp;
mod catalogue;
mod claude;
mod codex;
mod delegation;
mod discovery;
mod discovery_environment;
mod driver;
mod engine_task;
mod event_delivery;
mod harness_process;
mod harness_version;
mod late_frames;
#[cfg(test)]
mod lifecycle_tests;
mod permission_contract;
mod permission_policy;
mod permission_target;
mod permissions;
mod question_form;
mod question_notice;
mod question_replies;
mod questions;
mod scripted;
#[cfg(any(test, feature = "snapshots"))]
pub mod stress_data;
#[cfg(test)]
mod test_log;
mod thread_folder;
mod thread_log;
mod thread_mode;
mod thread_recovery;
mod thread_store;
mod thread_task;
mod thread_turn;
mod tool_server;
mod tool_settlement;
mod turn_stop;

use std::fmt;
use std::path::{Path, PathBuf};

pub use avcode_storage::previous_store_copy;
use std::sync::Arc;
use std::time::Duration;

use avcode_events::{Command, ThreadId};
use tokio::sync::mpsc;

use crate::harness_process::ProcessGroups;
use crate::thread_store::{StorageConfig, StorageThread, ThreadStore};
use crate::turn_stop::{Incoming, TurnStops};

pub use crate::acp::AcpConfig;
pub use crate::claude::ClaudeConfig;
#[cfg(feature = "snapshots")]
pub use crate::claude::measure as session_measure;
pub use crate::codex::CodexConfig;
pub use crate::codex::diagnostic as codex_diagnostic;
pub use crate::discovery_environment::DiscoveryEnvironment;
pub use crate::driver::{
    BoxFuture, DriverError, DriverSession, PermissionDetails, PermissionReply, Prompt,
    QuestionReply, Turn,
};
pub use crate::event_delivery::EngineEvents;
pub use crate::scripted::{
    MARKDOWN_TOUR, Script, ScriptDelegation, ScriptDelegationMatch, ScriptStep, ScriptTool,
};
pub use crate::thread_log::{LogError, LogStore, MemoryLog, MemoryStore, ThreadLog};
pub use crate::thread_store::opening::{
    DataFolderLease, DatabaseOpenError, DatabaseOpenFailure, StorageUpgradeNotice,
};
pub use avcode_discovery::Environment as ProbeEnvironment;

/// How to start the engine.
pub struct EngineConfig {
    storage: StorageConfig,
    drivers: DriverConfig,
    discovery: Option<DiscoveryEnvironment>,
    bridge: Option<PathBuf>,
    tool_server_base: Option<PathBuf>,
}

struct DriverConfig {
    scripts: scripted::Scripts,
    delegation_routes: delegation::routes::Routes,
    script_delay_factor: f64,
    cancel_grace: Duration,
    idle_timeout: Duration,
    groups: ProcessGroups,
    antigravity: Option<AcpConfig>,
    claude: Option<ClaudeConfig>,
    codex: Option<CodexConfig>,
    #[cfg(test)]
    test_driver: Option<lifecycle_tests::DriverFactory>,
    #[cfg(test)]
    test_session_opens: Option<Arc<std::sync::atomic::AtomicUsize>>,
    #[cfg(test)]
    test_ids: std::collections::VecDeque<ThreadId>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            storage: StorageConfig::Memory(Arc::new(MemoryStore)),
            discovery: None,
            bridge: None,
            tool_server_base: None,
            drivers: DriverConfig {
                scripts: scripted::Scripts::default(),
                delegation_routes: delegation::routes::Routes::default(),
                script_delay_factor: 1.0,
                cancel_grace: Duration::from_secs(5),
                idle_timeout: Duration::from_secs(5 * 60),
                groups: ProcessGroups::default(),
                antigravity: None,
                claude: None,
                codex: None,
                #[cfg(test)]
                test_driver: None,
                #[cfg(test)]
                test_session_opens: None,
                #[cfg(test)]
                test_ids: Default::default(),
            },
        }
    }
}

impl fmt::Debug for EngineConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EngineConfig")
            .field("storage", &self.storage)
            .field("discovery_enabled", &self.discovery.is_some())
            .field("script_delay_factor", &self.drivers.script_delay_factor)
            .field("cancel_grace", &self.drivers.cancel_grace)
            .finish_non_exhaustive()
    }
}

impl EngineConfig {
    /// Selects the executable that dispatches the local MCP bridge role.
    /// The installed app uses its own executable; replays can select a stand-in.
    pub fn mcp_bridge(mut self, executable: impl Into<PathBuf>) -> Self {
        self.bridge = Some(executable.into());
        self
    }

    /// Gives replays their own local tool server directory.
    #[doc(hidden)]
    pub fn tool_server_base(mut self, path: impl Into<PathBuf>) -> Self {
        self.tool_server_base = Some(path.into());
        self
    }

    /// Uses a custom in-memory log store.
    pub fn log_store(mut self, store: Arc<dyn LogStore>) -> Self {
        self.storage = StorageConfig::Memory(store);
        self
    }

    /// Keeps threads and their logs in a SQLite file in an existing directory.
    /// In memory by default.
    pub fn database_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.storage = StorageConfig::Disk(path.into());
        self
    }

    /// Makes a script available to scripted threads under `name`, next to the
    /// built-in ones such as [`MARKDOWN_TOUR`].
    pub fn script(mut self, name: impl Into<String>, script: Script) -> Self {
        self.drivers.scripts.insert(name.into(), script);
        self
    }

    /// Registers a prepared child script for a harness and model selection.
    pub fn delegation_script(
        mut self,
        harness: avcode_events::Harness,
        model: impl Into<String>,
        script: Script,
    ) -> Self {
        let model = model.into();
        let name = format!("delegation:{harness:?}:{model}");
        self.drivers.scripts.insert(name.clone(), script);
        self.drivers
            .delegation_routes
            .register(harness, model, name);
        self
    }

    /// Multiplies every delay in every script: 0 plays scripts at once, 2
    /// plays them at half speed.
    pub fn script_delay_factor(mut self, factor: f64) -> Self {
        self.drivers.script_delay_factor = factor.max(0.0);
        self
    }

    /// How long a driver may take to stop after a cancel before the engine
    /// ends the turn without it.
    pub fn cancel_grace(mut self, grace: Duration) -> Self {
        self.drivers.cancel_grace = grace;
        self
    }

    /// Selects an explicit Claude Code executable, taking precedence over discovery.
    pub fn claude(mut self, config: ClaudeConfig) -> Self {
        self.drivers.claude = Some(config);
        self
    }

    /// Selects an explicit Antigravity executable, taking precedence over discovery.
    pub fn antigravity(mut self, config: AcpConfig) -> Self {
        self.drivers.antigravity = Some(config);
        self
    }

    /// Selects an explicit Codex executable, taking precedence over discovery.
    pub fn codex(mut self, config: CodexConfig) -> Self {
        self.drivers.codex = Some(config);
        self
    }

    /// Enables discovery with these inputs. The engine probes at startup and
    /// when asked to refresh. By default discovery is switched off.
    pub fn discovery(mut self, environment: DiscoveryEnvironment) -> Self {
        self.discovery = Some(environment);
        self
    }
}

/// Starts the engine on a Tokio runtime of its own.
///
/// Opens the configured file and loads the thread index before returning.
/// The caller does not need Tokio: [`Engine::send`] never blocks, and
/// [`EngineEvents`] can be awaited from any executor.
pub fn start(config: EngineConfig) -> std::io::Result<(Engine, EngineEvents)> {
    start_with_upgrade_notice(config, None)
}

/// Starts the engine, optionally reporting a thread database upgrade before startup finishes.
pub fn start_with_upgrade_notice(
    config: EngineConfig,
    notice: Option<StorageUpgradeNotice>,
) -> std::io::Result<(Engine, EngineEvents)> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("avcode-engine")
        .enable_all()
        .build()?;
    let (commands, command_rx) = mpsc::unbounded_channel();
    let (event_tx, events) = event_delivery::channel();
    let database = match &config.storage {
        StorageConfig::Disk(path) => Some(path.clone()),
        StorageConfig::Memory(_) => None,
    };
    let (store, mut threads, storage_thread) =
        match ThreadStore::start_with_upgrade_notice(config.storage, event_tx.clone(), notice) {
            Ok(started) => started,
            Err(error) => {
                runtime.shutdown_background();
                return Err(error);
            }
        };
    // The storage worker holds the database owner lock until shutdown.
    let executable = config.bridge.or_else(|| {
        std::env::current_exe()
            .ok()
            .filter(|path| path.file_stem().is_some_and(|name| name == "avcode"))
    });
    let (server, socket_path) = match executable {
        Some(executable) if executable.is_absolute() => {
            match tool_server::start(
                &runtime,
                database.as_deref(),
                executable,
                config.tool_server_base.as_deref(),
            ) {
                Ok((server, path)) => (Some(server), Some(path)),
                Err(error) => {
                    log::warn!(
                        "avcode's local tool server is unavailable ({:?})",
                        error.kind()
                    );
                    (None, None)
                }
            }
        }
        _ => (None, None),
    };
    let groups = config.drivers.groups.clone();
    let kept_upgrade_copy = threads.kept_upgrade_copy.take();
    if let Some(journal) = threads.process_journal.take() {
        groups.set_journal(journal);
    }
    let stops = TurnStops::default();
    let task = engine_task::EngineTask::new(
        config.drivers,
        config.discovery,
        (store, threads),
        (command_rx, stops.clone()),
        event_tx.clone(),
        server,
    );
    runtime.spawn(task.run());
    Ok((
        Engine {
            runtime: Some(runtime),
            groups,
            commands,
            stops,
            storage_thread,
            socket_path,
            events: event_tx,
            kept_upgrade_copy,
        },
        events,
    ))
}

/// The app's end of the command channel. Dropping it stops the engine.
#[derive(Debug)]
pub struct Engine {
    runtime: Option<tokio::runtime::Runtime>,
    groups: ProcessGroups,
    commands: mpsc::UnboundedSender<Incoming>,
    stops: TurnStops,
    storage_thread: Option<StorageThread>,
    socket_path: Option<tool_server::SocketPath>,
    events: event_delivery::EventSender,
    kept_upgrade_copy: Option<PathBuf>,
}

impl Engine {
    /// The older copy that was kept because startup could not verify its descent.
    pub fn kept_upgrade_copy(&self) -> Option<&Path> {
        self.kept_upgrade_copy.as_deref()
    }

    /// Startup guidance for a previous store copy that could not be retired.
    pub fn kept_upgrade_copy_notice(&self) -> Option<String> {
        self.kept_upgrade_copy()
            .map(avcode_storage::kept_upgrade_copy_notice)
    }

    /// Sends a command. Never blocks; the answer arrives as engine events.
    pub fn send(&self, command: Command) -> Result<(), EngineSendError> {
        self.send_with_start_id(command, None)
    }

    /// Prepared harness tests use this to issue a version for their known fixture before answering.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn answer_fixture_permission(&self, mut command: Command) -> Result<(), EngineSendError> {
        if self.runtime.is_none() || !matches!(command, Command::AnswerPermission { .. }) {
            return Err(EngineStopped);
        }
        if !self.events.admit(&mut command)? {
            return Ok(());
        }
        let request = command.request_id();
        self.commands
            .send(Incoming {
                command,
                turn: None,
                stop_answer: turn_stop::StopAnswer::Idle,
                start_id: None,
                fixture_permission: true,
            })
            .map_err(|_| {
                self.events.release_admission(request);
                EngineStopped
            })
    }

    /// Assigns an identity before a first-message draft records its start.
    pub fn new_thread_id() -> ThreadId {
        ThreadId::new(uuid::Uuid::new_v4().to_string())
    }

    /// Sends a start command with an identity already recorded by the app.
    pub fn send_with_start_id(
        &self,
        mut command: Command,
        start_id: Option<ThreadId>,
    ) -> Result<(), EngineSendError> {
        if self.runtime.is_none() {
            return Err(EngineStopped);
        }
        if !self.events.admit(&mut command)? {
            return Ok(());
        }
        let request = command.request_id();
        self.stops
            .send(&self.commands, command, start_id)
            .inspect_err(|_| self.events.release_admission(request))
    }

    /// Shares the existing owner lock once with the app's draft store.
    pub fn take_data_folder_lease(&mut self) -> Option<DataFolderLease> {
        self.storage_thread.as_mut()?.take_lease()
    }

    /// Synchronously stops all harness process groups and closes the engine.
    /// Call this on app quit while the operating system still runs the app.
    pub fn shutdown(&mut self) {
        self.groups.shutdown();
        self.events.close();
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
        drop(self.socket_path.take());
        drop(self.storage_thread.take());
    }
}

/// The engine did not accept a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineSendError {
    Stopped,
    /// The command can be retried after reading more engine events.
    Busy,
}

pub use EngineSendError::Stopped as EngineStopped;

impl fmt::Display for EngineSendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Stopped => "the engine has stopped",
            Self::Busy => "the engine is busy; read pending replies and retry the command",
        })
    }
}

impl std::error::Error for EngineSendError {}

impl Drop for Engine {
    fn drop(&mut self) {
        self.shutdown();
    }
}
