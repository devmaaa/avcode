//! Private messages joining the engine task to the owners of thread logs.

use avcode_events::{
    DelegationCall, DelegationError, DelegationId, DelegationReply, DelegationResult,
    EngineMessageSource, PermissionMode, ThreadEvent, ThreadId, TurnId, WakeId,
};
use avcode_storage::DelegationWrite;
use tokio::sync::{mpsc, oneshot};

use crate::driver::{PermissionRequest, Prompt};

use super::policy::ResultDelivery;
use crate::thread_task::ThreadCommand;

pub(crate) type DelegationSender = mpsc::UnboundedSender<Notice>;

#[derive(Clone, Debug)]
pub(crate) struct Origin {
    pub thread: ThreadId,
    pub turn: TurnId,
}

#[derive(Debug)]
pub(crate) struct Invocation {
    pub call: DelegationCall,
    pub reply: Caller,
}

#[derive(Debug)]
pub(crate) enum Caller {
    Driver(oneshot::Sender<DelegationReply>),
    #[cfg(unix)]
    Bridge {
        reply: oneshot::Sender<crate::tool_server::Reply>,
        progress: Option<oneshot::Sender<()>>,
    },
}

impl Caller {
    pub(crate) fn withdrew(&self) -> bool {
        match self {
            Self::Driver(_) => false,
            #[cfg(unix)]
            Self::Bridge { reply, .. } => reply.is_closed(),
        }
    }

    pub(crate) fn send(self, result: DelegationReply) {
        self.send_query(result, None);
    }

    pub(crate) fn send_query(self, answer: DelegationReply, delivery: Option<ResultDelivery>) {
        #[cfg(not(unix))]
        let _ = delivery;
        match self {
            Self::Driver(reply) => {
                let _ = reply.send(answer);
            }
            #[cfg(unix)]
            Self::Bridge { reply, .. } => {
                let _ = reply.send(crate::tool_server::Reply { answer, delivery });
            }
        }
    }

    pub(crate) fn accepted(&mut self) {
        #[cfg(unix)]
        if let Self::Bridge { progress, .. } = self
            && let Some(progress) = progress.take()
        {
            let _ = progress.send(());
        }
    }
}

pub(crate) enum Notice {
    Began(Origin, Option<EngineMessageSource>),
    Ended(Origin, DelegationResult),
    Invoke(Origin, Invocation),
    Permission(ThreadId, DelegationId, PermissionAnswer),
    WakeAccepted(Origin, WakeId),
    WakeNotTakenUp(Origin, WakeId),
    WakeReceiptCandidates(ThreadId, oneshot::Sender<Vec<WakeId>>),
    ConfirmedWakeReceipts(ThreadId, Vec<WakeId>),
    WakeDispatched(Origin, WakeId, oneshot::Sender<bool>),
    Retired(ThreadId, Vec<ThreadCommand>),
}

#[derive(Clone, Copy)]
pub(crate) enum PermissionAnswer {
    Allow,
    Refuse,
    TurnEnded,
}

#[derive(Debug)]
pub(crate) struct Journal {
    pub events: Vec<ThreadEvent>,
    pub write: DelegationWrite,
    pub authority: Option<(TurnId, PermissionMode)>,
    pub approval: Option<PermissionRequest>,
    pub ack: oneshot::Sender<Result<Option<TurnId>, DelegationError>>,
}

impl Journal {
    pub(crate) fn stops_subtree(&self) -> bool {
        self.events
            .iter()
            .any(|event| matches!(event, ThreadEvent::SubtreeStopRequested))
    }
}

#[derive(Debug)]
pub(crate) struct SubtreeBarrier {
    pub entered: oneshot::Sender<()>,
    pub release: oneshot::Receiver<bool>,
}

impl SubtreeBarrier {
    pub(crate) async fn wait(self) -> bool {
        let _ = self.entered.send(());
        self.release.await.unwrap_or(false)
    }
}

#[derive(Debug)]
pub(crate) struct WakeOrder {
    pub prompt: Prompt,
    pub journal: Journal,
}

pub(crate) struct TurnStart {
    pub prompt: Prompt,
    pub port: Option<TurnPort>,
}

pub(crate) struct TurnPort {
    pub origin: Origin,
    pub sender: DelegationSender,
}
