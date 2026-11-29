//! The engine task: owns the thread tree and routes commands by thread id.
//! It never touches a thread's log or driver session; those belong to the
//! thread's own task.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use avcode_events::{Command, DriverSpec, EngineEvent, RequestId, ThreadId, ThreadInfo};
use tokio::sync::mpsc;

use crate::EngineConfig;
use crate::driver::DriverSession;
use crate::scripted::ScriptedSession;
use crate::thread_task::{ThreadCommand, ThreadTask};

struct ThreadNode {
    /// The thread's place in the tree: its parent is in `info.parent`.
    info: ThreadInfo,
    inbox: mpsc::UnboundedSender<ThreadCommand>,
}

pub(crate) struct EngineTask {
    config: Arc<EngineConfig>,
    commands: mpsc::UnboundedReceiver<Command>,
    events: mpsc::UnboundedSender<EngineEvent>,
    threads: HashMap<ThreadId, ThreadNode>,
    ids: ThreadIds,
}

impl EngineTask {
    pub(crate) fn new(
        config: EngineConfig,
        commands: mpsc::UnboundedReceiver<Command>,
        events: mpsc::UnboundedSender<EngineEvent>,
    ) -> Self {
        Self {
            config: Arc::new(config),
            commands,
            events,
            threads: HashMap::new(),
            ids: ThreadIds::new(),
        }
    }

    pub(crate) async fn run(mut self) {
        while let Some(command) = self.commands.recv().await {
            self.handle(command);
        }
        // Dropping the thread inboxes stops every thread task.
        log::debug!("engine stopped");
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::StartThread {
                request,
                driver,
                parent,
            } => self.start_thread(request, driver, parent),
            Command::SendPrompt { thread, text } => {
                self.route(thread, ThreadCommand::Prompt { text });
            }
            Command::CancelTurn { thread } => self.route(thread, ThreadCommand::Cancel),
            Command::AnswerPermission {
                thread,
                id,
                outcome,
            } => self.route(thread, ThreadCommand::AnswerPermission { id, outcome }),
            Command::ReplayThread { thread, after } => {
                self.route(thread, ThreadCommand::Replay { after });
            }
            Command::Unknown => self.reject(None, None, "unknown command".into()),
        }
    }

    fn start_thread(&mut self, request: RequestId, driver: DriverSpec, parent: Option<ThreadId>) {
        if let Some(parent) = &parent
            && !self.threads.contains_key(parent)
        {
            self.reject(None, Some(request), format!("no thread {parent}"));
            return;
        }
        let session = match self.open_session(&driver) {
            Ok(session) => session,
            Err(reason) => return self.reject(None, Some(request), reason),
        };
        let id = self.ids.next();
        let log = match self.config.log_store.open(&id) {
            Ok(log) => log,
            Err(error) => {
                return self.reject(None, Some(request), format!("could not open its log: {error}"));
            }
        };

        let info = ThreadInfo {
            id: id.clone(),
            parent,
            driver,
        };
        // Announced before the thread task exists, so that the app always
        // learns of a thread before any of its events.
        self.publish(EngineEvent::ThreadStarted {
            request: Some(request),
            thread: info.clone(),
        });

        let (inbox, thread_commands) = mpsc::unbounded_channel();
        let task = ThreadTask::new(
            id.clone(),
            session,
            log,
            thread_commands,
            self.events.clone(),
            self.config.cancel_grace,
        );
        tokio::spawn(task.run());
        self.threads.insert(id, ThreadNode { info, inbox });
    }

    fn open_session(&self, driver: &DriverSpec) -> Result<Box<dyn DriverSession>, String> {
        match driver {
            DriverSpec::Scripted { script } => {
                let script = self
                    .config
                    .scripts
                    .get(script)
                    .ok_or_else(|| format!("no script named {script:?}"))?;
                Ok(Box::new(ScriptedSession::new(
                    script.clone(),
                    self.config.script_delay_factor,
                )))
            }
            DriverSpec::Unknown => Err("unknown driver".into()),
        }
    }

    fn route(&self, thread: ThreadId, command: ThreadCommand) {
        match self.threads.get(&thread) {
            Some(node) if node.inbox.send(command).is_ok() => {}
            Some(node) => {
                let reason = format!("thread {} has stopped", node.info.id);
                self.reject(Some(thread), None, reason);
            }
            None => {
                let reason = format!("no thread {thread}");
                self.reject(Some(thread), None, reason);
            }
        }
    }

    fn reject(&self, thread: Option<ThreadId>, request: Option<RequestId>, reason: String) {
        log::debug!("command rejected: {reason}");
        self.publish(EngineEvent::CommandRejected {
            thread,
            request,
            reason,
        });
    }

    fn publish(&self, event: EngineEvent) {
        // An error means the app has gone; there is nobody left to tell.
        let _ = self.events.send(event);
    }
}

/// Makes thread ids that stay unique across runs of the engine without a
/// stored counter: the engine's start time, then a counter.
///
/// Storage in phase 1 may replace this with ids it assigns itself.
struct ThreadIds {
    prefix: String,
    next: u64,
}

impl ThreadIds {
    fn new() -> Self {
        let started = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_millis());
        Self {
            prefix: format!("{started:x}"),
            next: 1,
        }
    }

    fn next(&mut self) -> ThreadId {
        let id = ThreadId::new(format!("{}-{}", self.prefix, self.next));
        self.next += 1;
        id
    }
}
