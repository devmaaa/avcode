//! Routes authenticated MCP calls through the same authority as the scripted driver.

use avcode_events::DriverSpec;
use avcode_events::{ThreadId, TurnId};
use avcode_storage::ThreadRecord;

use crate::tool_server::{Message, Registration};

use super::EngineTask;

impl EngineTask {
    pub(super) fn register_tool_server(&mut self, record: &ThreadRecord) -> Option<Registration> {
        if record.info.parent.is_some()
            || matches!(
                record.info.driver,
                DriverSpec::Scripted { .. } | DriverSpec::Unknown
            )
        {
            return None;
        }
        #[cfg(unix)]
        if let Some(server) = &mut self.tool_server {
            return server.register(record.info.id.clone()).ok();
        }
        None
    }

    pub(super) fn prune_tool_server(&mut self) {
        #[cfg(unix)]
        if let Some(server) = &mut self.tool_server {
            server.prune();
        }
    }

    pub(super) fn tool_server_turn(&self, _thread: &ThreadId, _turn: Option<TurnId>) {
        #[cfg(unix)]
        if let Some(server) = &self.tool_server {
            server.set_turn(_thread, _turn);
        }
    }

    pub(super) async fn tool_server_message(&mut self, message: Message) {
        #[cfg(unix)]
        match message {
            Message::Bind(capability, reply) => {
                if let Some(server) = &self.tool_server {
                    server.authenticate(capability, reply);
                }
            }
            Message::Claim(candidate, peer, reply) => {
                let refused = self
                    .tool_server
                    .as_mut()
                    .and_then(|server| server.claim(&candidate, peer, reply));
                if let Some(thread) = refused {
                    self.record_refusal(&thread, avcode_events::ThreadEvent::ToolServerUnavailable)
                        .await;
                }
            }
            Message::Release(id, thread, reply) => {
                if let Some(server) = &mut self.tool_server {
                    server.release(id);
                }
                if let Some(reply) = reply {
                    let _ = reply.send(());
                }
                self.withdraw_disconnected_calls(thread).await;
            }
            Message::Unregister(id) => {
                if let Some(server) = &mut self.tool_server {
                    server.unregister(id);
                }
            }
            Message::Call(call) => self.tool_server_call(call).await,
            Message::Sweep(thread) => self.withdraw_disconnected_calls(thread).await,
        }
        #[cfg(not(unix))]
        match message {}
    }
}

#[cfg(unix)]
impl EngineTask {
    async fn tool_server_call(&mut self, mut call: crate::tool_server::Call) {
        use crate::delegation::{
            channel::{Caller, Invocation, Origin},
            policy::error,
        };
        use avcode_events::{DelegationCall, DelegationErrorCode};

        if call.reply.is_closed() || !matches!(call.session.has_changed(), Ok(false)) {
            return;
        }
        if self
            .delegation
            .active
            .get(&call.thread)
            .is_none_or(|active| active.turn != call.turn)
        {
            let _ = call.reply.send(crate::tool_server::Reply {
                answer: Err(error(DelegationErrorCode::NoActiveTurn)),
                delivery: None,
            });
            return;
        }
        let turn = call.turn;
        if let DelegationCall::Delegate(args) = &mut call.call
            && args.client_request_id.is_empty()
        {
            args.client_request_id = crate::tool_server::request_id(turn, args);
        }
        self.delegation_call(
            Origin {
                thread: call.thread,
                turn,
            },
            Invocation {
                call: call.call,
                reply: Caller::Bridge {
                    reply: call.reply,
                    progress: call.progress,
                },
            },
        )
        .await;
    }

    async fn withdraw_disconnected_calls(&mut self, thread: ThreadId) {
        let pending: Vec<_> = self
            .delegation
            .roots
            .get(&thread)
            .into_iter()
            .flat_map(|ledger| ledger.requests.iter())
            .filter(|receipt| receipt.reply.is_none())
            .filter_map(|receipt| {
                receipt
                    .assignment
                    .as_ref()
                    .map(|assignment| assignment.status.id.clone())
            })
            .filter(|id| self.delegation.all_callers_gone(id))
            .collect();
        for id in pending {
            let _ = self.cancel_assignment(&thread, &id).await;
        }
    }
}
