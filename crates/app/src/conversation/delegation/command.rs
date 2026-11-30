//! Pending delegation commands are matched by request ID.

use std::collections::HashMap;

use avcode_events::{Command, DelegationId, RejectionKind, RequestId, ThreadId};

use crate::rejection;
pub(crate) use Operation as DelegationCommand;

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub(crate) enum Operation {
    Cancel(DelegationId),
    Stop,
    Deliver,
}

#[derive(Default)]
pub(crate) struct Commands {
    pending: HashMap<Operation, RequestId>,
    pub(crate) notice: Option<Notice>,
}

pub(crate) struct Notice {
    pub(crate) text: String,
    pub(crate) rejected: bool,
}

impl Operation {
    pub(crate) fn command(&self, thread: ThreadId, request: RequestId) -> Command {
        let request = Some(request);
        match self {
            Self::Cancel(id) => Command::CancelDelegation {
                parent: thread,
                delegation: id.clone(),
                request,
            },
            Self::Stop => Command::StopSubtree {
                root: thread,
                request,
            },
            Self::Deliver => Command::DeliverDelegationResults {
                parent: thread,
                request,
            },
        }
    }

    fn accepted(&self) -> &'static str {
        match self {
            Self::Cancel(_) => "Cancellation request accepted.",
            Self::Stop => "Stop request accepted.",
            Self::Deliver => "Delivery request accepted.",
        }
    }

    fn rejected(&self, kind: RejectionKind) -> &'static str {
        match (self, kind) {
            (Self::Cancel(_), RejectionKind::Other | RejectionKind::NoTurnRunning) => {
                "Couldn’t cancel this delegation. Check its current state."
            }
            (Self::Stop, RejectionKind::Other | RejectionKind::NoTurnRunning) => {
                "Couldn’t stop these threads. Check their current state."
            }
            (Self::Deliver, RejectionKind::Other | RejectionKind::NoTurnRunning) => {
                "Couldn’t deliver the results. Wait for a cohort to finish and the parent to be idle."
            }
            _ => rejection::notice(kind, rejection::Scope::Thread)
                .unwrap_or("This delegation command is no longer available."),
        }
    }
}

impl Commands {
    pub(crate) fn pending(&self, operation: &Operation) -> bool {
        self.pending.contains_key(operation)
    }

    pub(crate) fn start(&mut self, operation: Operation, request: RequestId) {
        self.pending.insert(operation, request);
        self.notice = None;
    }

    pub(crate) fn finish(&mut self, request: RequestId, rejection: Option<RejectionKind>) -> bool {
        let Some(operation) = self
            .pending
            .iter()
            .find_map(|(operation, &pending)| (request == pending).then(|| operation.clone()))
        else {
            return false;
        };
        self.pending.remove(&operation);
        let text = rejection.map_or_else(|| operation.accepted(), |kind| operation.rejected(kind));
        self.notice = Some(Notice {
            text: text.into(),
            rejected: rejection.is_some(),
        });
        true
    }

    pub(crate) fn disconnect(&mut self) {
        self.pending.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::{Commands, Operation};
    use avcode_events::{DelegationId, RejectionKind, RequestId};

    #[test]
    fn each_command_settles_only_on_its_own_reply() {
        let mut commands = Commands::default();
        let cancel = Operation::Cancel(DelegationId("one".into()));
        commands.start(cancel.clone(), RequestId(3));
        commands.start(Operation::Stop, RequestId(4));
        assert!(!commands.finish(RequestId(2), None));
        assert!(commands.finish(RequestId(3), Some(RejectionKind::Other)));
        assert!(!commands.pending(&cancel));
        assert!(commands.notice.as_ref().unwrap().rejected);
        assert!(commands.pending(&Operation::Stop));
        assert!(commands.finish(RequestId(4), None));
        assert!(!commands.pending(&Operation::Stop));
        assert!(!commands.notice.as_ref().unwrap().rejected);
    }
}
