//! Owns the thread index and routes commands to running thread tasks.
//! Saved threads have an index entry even while no driver is open.

mod commands;
mod delegation;
mod reopen;
mod run;
mod session;
mod start;
mod tool_server;

use std::collections::HashMap;

use avcode_events::{EngineEvent, RejectionKind, RequestId, ThreadId};
use tokio::sync::mpsc;

use crate::delegation::Supervisor;
use crate::discovery::Discovery;
use crate::driver::DriverSession;
use crate::event_delivery::EventSender;
use crate::thread_log::{LogError, recording::ThreadLogRecorder};
use crate::thread_mode::ThreadMode;
use crate::thread_mode::index::ModeIndex;
use crate::thread_store::ThreadStore;
use crate::thread_task::{ThreadCommand, ThreadTask};
use crate::turn_stop::{Incoming, TurnStops};
use crate::{DiscoveryEnvironment, DriverConfig};

struct Rejection(RejectionKind, String);

impl From<LogError> for Rejection {
    fn from(error: LogError) -> Self {
        Self(error.kind, error.to_string())
    }
}

pub(crate) struct EngineTask {
    config: DriverConfig,
    discovery: Discovery,
    store: ThreadStore,
    commands: mpsc::UnboundedReceiver<Incoming>,
    stops: TurnStops,
    events: EventSender,
    threads: HashMap<ThreadId, Option<mpsc::UnboundedSender<ThreadCommand>>>,
    modes: ModeIndex,
    delegation: Supervisor,
    tool_server: crate::tool_server::ServerSlot,
}

impl EngineTask {
    pub(crate) fn new(
        config: DriverConfig,
        discovery: Option<DiscoveryEnvironment>,
        (store, saved): (ThreadStore, Vec<ThreadId>),
        (commands, stops): (mpsc::UnboundedReceiver<Incoming>, TurnStops),
        events: EventSender,
        tool_server: crate::tool_server::ServerSlot,
    ) -> Self {
        Self {
            config,
            discovery: Discovery::new(discovery),
            store,
            commands,
            stops,
            events,
            threads: saved.into_iter().map(|id| (id, None)).collect(),
            modes: ModeIndex::default(),
            delegation: Supervisor::new(),
            tool_server,
        }
    }

    fn spawn(
        &mut self,
        log: ThreadLogRecorder,
        session: Box<dyn DriverSession>,
        mode: ThreadMode,
        first: Option<ThreadCommand>,
    ) {
        let id = log.id.clone();
        let (inbox, commands) = mpsc::unbounded_channel();
        if let Some(first) = first {
            let _ = inbox.send(first);
        }
        let task = ThreadTask::new(session, commands, log, mode, self.config.cancel_grace)
            .with_stops(self.stops.clone())
            .with_delegation(self.delegation.sender.clone());
        self.threads.insert(id, Some(inbox));
        tokio::spawn(task.run());
    }

    async fn reject(
        &self,
        thread: Option<ThreadId>,
        request: Option<RequestId>,
        Rejection(kind, reason): Rejection,
    ) {
        log::debug!("command rejected: {reason}");
        self.publish(EngineEvent::CommandRejected {
            thread,
            request,
            kind,
            reason,
        })
        .await;
    }

    async fn publish(&self, event: EngineEvent) {
        self.events.publish(event).await;
    }
}
