//! Selects work for the engine task.

use avcode_events::{DiscoveryResult, EngineEvent, Harness, ThreadId};
use tokio::sync::mpsc;
use tokio::task::Id;

use crate::thread_log::LogError;
use crate::turn_stop::Incoming;

use crate::catalogue::Report;
use crate::discovery::Discovery;
use crate::tool_server::Server;

use super::{EngineTask, preparation::Preparations};

impl EngineTask {
    pub(crate) async fn run(mut self) {
        self.prepare().await;
        let mut prefer_prepared = false;
        let mut incoming_ahead = 0;
        loop {
            tokio::select! {
                biased;
                Some(news) = news(&mut self.discovery, &mut self.catalogue_reports.1) => self.harness_news(news).await,
                input = next_input(&mut self.commands, &mut self.preparation, prefer_prepared, &mut incoming_ahead) => {
                    let Some(input) = input else { break };
                    self.handle_input(input, &mut prefer_prepared).await;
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

    async fn handle_input(&mut self, input: Input, prefer_prepared: &mut bool) {
        match input {
            Input::Incoming(command) => {
                self.handle(command).await;
                *prefer_prepared = true;
            }
            Input::Prepared => {
                self.dispatch_prepared().await;
                *prefer_prepared = false;
            }
            Input::Notice => self.show_preparations().await,
            Input::PreparationDone(task, thread, result) => {
                self.preparation_finished(task, thread, result).await;
            }
        }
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

enum Input {
    Incoming(Incoming),
    Prepared,
    Notice,
    PreparationDone(Id, ThreadId, Result<(), LogError>),
}

async fn next_input(
    commands: &mut mpsc::UnboundedReceiver<Incoming>,
    preparation: &mut Preparations,
    prefer_prepared: bool,
    incoming_ahead: &mut usize,
) -> Option<Input> {
    let ready = !preparation.ready.is_empty() && *incoming_ahead == 0;
    let notice = preparation.deadline();
    tokio::select! {
        biased;
        (task, (thread, result)) = next_preparation(preparation) => {
            // Honor commands that arrived during the last slice, including
            // a delete behind earlier commands already in the inbox.
            *incoming_ahead = commands.len();
            Some(Input::PreparationDone(task, thread, result))
        }
        () = show_preparation_at(notice), if notice.is_some() => Some(Input::Notice),
        // Alternate deferred work with new commands when both are ready.
        () = std::future::ready(()), if ready && prefer_prepared => Some(Input::Prepared),
        command = commands.recv() => {
            *incoming_ahead = incoming_ahead.saturating_sub(1);
            command.map(Input::Incoming)
        }
        () = std::future::ready(()), if ready => Some(Input::Prepared),
    }
}

async fn next_preparation(
    preparation: &mut Preparations,
) -> (Id, (ThreadId, Result<(), LogError>)) {
    while let Some(result) = preparation.tasks.join_next_with_id().await {
        if let Ok(result) = result {
            return result;
        }
    }
    std::future::pending().await
}

async fn show_preparation_at(deadline: Option<tokio::time::Instant>) {
    if let Some(deadline) = deadline {
        tokio::time::sleep_until(deadline).await;
    }
}

#[cfg(test)]
mod tests;
