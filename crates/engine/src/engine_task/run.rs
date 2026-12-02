//! Selects work for the engine task.

use avcode_events::{DiscoveryResult, EngineEvent, Harness};
use tokio::sync::mpsc;

use crate::catalogue::Report;
use crate::discovery::Discovery;
use crate::tool_server::Server;

use super::EngineTask;

impl EngineTask {
    pub(crate) async fn run(mut self) {
        self.prepare().await;
        loop {
            tokio::select! {
                biased;
                Some(news) = news(&mut self.discovery, &mut self.catalogue_reports.1) => self.harness_news(news).await,
                command = self.commands.recv() => {
                    let Some(command) = command else { break };
                    self.handle(command).await;
                }
                Some(notice) = self.delegation.inbox.recv() => self.delegation_notice(notice).await,
                message = Server::next(&mut self.tool_server) => self.tool_server_message(message).await,
                () = std::future::ready(()), if !self.delegation.ready.is_empty() => {
                    self.next_automatic_wake().await;
                }
            }
        }
        log::debug!("engine stopped");
    }

    /// Repairs saved delegation state, loads saved catalogues and starts
    /// discovery, in that order.
    async fn prepare(&mut self) {
        self.recover_delegations().await;
        self.load_catalogues().await;
        self.discovery.start();
    }

    async fn harness_news(&mut self, news: HarnessNews) {
        match news {
            HarnessNews::Discovered((result, stale)) => {
                self.catalogues_discovered(&result, &stale).await;
                self.publish(EngineEvent::DiscoveryFinished { result })
                    .await;
            }
            HarnessNews::Catalogue(report) => self.catalogue_report(report).await,
        }
    }
}

/// What the engine learns about harnesses: a discovery result or a catalogue.
enum HarnessNews {
    Discovered((DiscoveryResult, Vec<Harness>)),
    Catalogue(Report),
}

async fn news(
    discovery: &mut Discovery,
    reports: &mut mpsc::UnboundedReceiver<Report>,
) -> Option<HarnessNews> {
    tokio::select! {
        biased;
        Some(result) = discovery.finished() => Some(HarnessNews::Discovered(result)),
        Some(report) = reports.recv() => Some(HarnessNews::Catalogue(report)),
        else => None,
    }
}
