//! Selects work for the engine task.

use avcode_events::EngineEvent;

use crate::tool_server::Server;

use super::EngineTask;

impl EngineTask {
    pub(crate) async fn run(mut self) {
        self.recover_delegations().await;
        self.discovery.start();
        loop {
            tokio::select! {
                biased;
                Some(result) = self.discovery.finished() => {
                    self.publish(EngineEvent::DiscoveryFinished { result }).await;
                }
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
}
