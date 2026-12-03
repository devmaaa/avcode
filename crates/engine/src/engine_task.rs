//! Owns the thread index and routes commands to running thread tasks.
//! Saved threads have an index entry even while no driver is open.

mod catalogues;
mod commands;
mod delegation;
mod preparation;
mod reopen;
mod run;
mod session;
mod start;
mod tool_server;

use std::collections::{HashMap, HashSet};

use avcode_events::{EngineEvent, RejectionKind, RequestId, ThreadId};
use tokio::sync::mpsc;

use crate::catalogue::{Catalogues, Report};
use crate::delegation::Supervisor;
use crate::discovery::Discovery;
use crate::driver::DriverSession;
use crate::event_delivery::EventSender;
use crate::thread_log::{LogError, recording::ThreadLogRecorder};
use crate::thread_mode::ThreadMode;
use crate::thread_mode::index::ModeIndex;
use crate::thread_store::{SavedThreads, ThreadStore};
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
    archived: HashSet<ThreadId>,
    modes: ModeIndex,
    preparation: preparation::Preparations,
    delegation: Supervisor,
    tool_server: crate::tool_server::ServerSlot,
    catalogues: Catalogues,
    catalogue_reports: (
        mpsc::UnboundedSender<Report>,
        mpsc::UnboundedReceiver<Report>,
    ),
}

impl EngineTask {
    pub(crate) fn new(
        config: DriverConfig,
        discovery: Option<DiscoveryEnvironment>,
        (store, saved): (ThreadStore, SavedThreads),
        (commands, stops): (mpsc::UnboundedReceiver<Incoming>, TurnStops),
        events: EventSender,
        tool_server: crate::tool_server::ServerSlot,
    ) -> Self {
        let prepared = config.delegation_routes.prepared_catalogues();
        let catalogues = Catalogues::new(
            Vec::new(),
            prepared
                .into_iter()
                .chain([crate::scripted::demo_catalogue()])
                .collect(),
        );
        Self {
            catalogues,
            catalogue_reports: mpsc::unbounded_channel(),
            config,
            discovery: Discovery::new(discovery),
            store,
            commands,
            stops,
            events,
            threads: saved.ids.into_iter().map(|id| (id, None)).collect(),
            archived: saved.archived,
            modes: ModeIndex::default(),
            preparation: preparation::Preparations::default(),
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
            .with_idle_timeout(self.config.idle_timeout)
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
