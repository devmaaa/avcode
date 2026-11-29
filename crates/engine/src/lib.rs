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

mod driver;
mod engine_task;
mod thread_log;
mod scripted;
mod thread_task;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use avcode_events::{Command, EngineEvent};
use tokio::sync::mpsc;

pub use crate::driver::{
    BoxFuture, DriverError, DriverSession, PermissionReply, Prompt, Turn,
};
pub use crate::thread_log::{LogError, LogStore, MemoryLog, MemoryStore, ThreadLog};
pub use crate::scripted::{MARKDOWN_TOUR, Script, ScriptStep};

/// How to start the engine.
pub struct EngineConfig {
    log_store: Arc<dyn LogStore>,
    scripts: scripted::Scripts,
    script_delay_factor: f64,
    cancel_grace: Duration,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            log_store: Arc::new(MemoryStore),
            scripts: scripted::Scripts::default(),
            script_delay_factor: 1.0,
            cancel_grace: Duration::from_secs(5),
        }
    }
}

impl fmt::Debug for EngineConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EngineConfig")
            .field("log_store", &self.log_store)
            .field("script_delay_factor", &self.script_delay_factor)
            .field("cancel_grace", &self.cancel_grace)
            .finish_non_exhaustive()
    }
}

impl EngineConfig {
    /// Where thread logs are kept. In memory by default.
    pub fn log_store(mut self, store: Arc<dyn LogStore>) -> Self {
        self.log_store = store;
        self
    }

    /// Makes a script available to scripted threads under `name`, next to the
    /// built-in ones such as [`MARKDOWN_TOUR`].
    pub fn script(mut self, name: impl Into<String>, script: Script) -> Self {
        self.scripts.insert(name.into(), script);
        self
    }

    /// Multiplies every delay in every script: 0 plays scripts at once, 2
    /// plays them at half speed.
    pub fn script_delay_factor(mut self, factor: f64) -> Self {
        self.script_delay_factor = factor.max(0.0);
        self
    }

    /// How long a driver may take to stop after a cancel before the engine
    /// ends the turn without it.
    pub fn cancel_grace(mut self, grace: Duration) -> Self {
        self.cancel_grace = grace;
        self
    }
}

/// Starts the engine on a Tokio runtime of its own.
///
/// The caller does not need Tokio: [`Engine::send`] never blocks, and
/// [`EngineEvents`] can be awaited from any executor.
pub fn start(config: EngineConfig) -> std::io::Result<(Engine, EngineEvents)> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("avcode-engine")
        .enable_all()
        .build()?;
    let (commands, command_rx) = mpsc::unbounded_channel();
    let (event_tx, events) = mpsc::unbounded_channel();
    runtime.spawn(engine_task::EngineTask::new(config, command_rx, event_tx).run());
    Ok((
        Engine {
            runtime: Some(runtime),
            commands,
        },
        EngineEvents { events },
    ))
}

/// The app's end of the command channel. Dropping it stops the engine.
#[derive(Debug)]
pub struct Engine {
    runtime: Option<tokio::runtime::Runtime>,
    commands: mpsc::UnboundedSender<Command>,
}

impl Engine {
    /// Sends a command. Never blocks; the answer arrives as engine events.
    pub fn send(&self, command: Command) {
        if self.commands.send(command).is_err() {
            log::error!("the engine has stopped; command dropped");
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // Does not wait for tasks, so it is safe on any thread. Once drivers
        // run harness processes, stopping them will need a graceful step here.
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

/// The stream of engine events. Its futures need no Tokio runtime, so it can
/// be awaited from GPUI's executor or any other.
///
/// Events are never dropped and never wait for the reader: the engine does not
/// slow down for the interface, and the reader takes what has piled up in one
/// go with [`EngineEvents::recv_batch`].
#[derive(Debug)]
pub struct EngineEvents {
    events: mpsc::UnboundedReceiver<EngineEvent>,
}

impl EngineEvents {
    /// Waits for the next engine event. `None` once the engine has stopped.
    pub async fn recv(&mut self) -> Option<EngineEvent> {
        self.events.recv().await
    }

    /// The next engine event if one is waiting.
    pub fn try_recv(&mut self) -> Option<EngineEvent> {
        self.events.try_recv().ok()
    }

    /// Waits for at least one engine event, then takes every event already
    /// waiting, so that a reader can handle a burst and redraw once. `None`
    /// once the engine has stopped.
    pub async fn recv_batch(&mut self) -> Option<Vec<EngineEvent>> {
        let first = self.events.recv().await?;
        let mut batch = Vec::with_capacity(1 + self.events.len());
        batch.push(first);
        while let Ok(event) = self.events.try_recv() {
            batch.push(event);
        }
        Some(batch)
    }
}
