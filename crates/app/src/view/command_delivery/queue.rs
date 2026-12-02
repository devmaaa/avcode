//! Keeps ordered commands until there is room for their receipts.

use std::collections::{HashMap, VecDeque};

use avcode_engine::EngineSendError;
use avcode_events::{Command, EngineEvent, MAX_DECISION_REPLY_BYTES, RequestId, ThreadId};

const OUTSTANDING: usize = 48;
// Reserve space by the largest encoded reply each read can produce. Long
// replays and full thread lists run alone because they have no page limit.
const READ_MIB: usize = 24;
const DECISION_REPLY_MIB: usize = MAX_DECISION_REPLY_BYTES.div_ceil(1024 * 1024);

#[derive(Default)]
pub(in crate::view) struct Queue {
    controls: VecDeque<Outgoing>,
    reads: VecDeque<Outgoing>,
    sent: HashMap<RequestId, Receipt>,
    bytes: usize,
}

struct Outgoing {
    command: Command,
    start_id: Option<ThreadId>,
    receipt: Receipt,
}

#[derive(Clone, Copy)]
struct Receipt {
    mib: usize,
    anonymous: bool,
}

impl Queue {
    pub(super) fn push(&mut self, mut command: Command, start_id: Option<ThreadId>, id: RequestId) {
        if matches!(command, Command::DiscoverHarnesses)
            && self
                .controls
                .back()
                .is_some_and(|item| matches!(item.command, Command::DiscoverHarnesses))
        {
            return;
        }
        let anonymous = command.supply_request_id(id);
        let mib = read_cost(&command);
        let outgoing = Outgoing {
            command,
            start_id,
            receipt: Receipt { mib, anonymous },
        };
        if mib == 0 {
            self.controls.push_back(outgoing);
        } else {
            self.reads
                .retain(|prior| !supersedes(&outgoing.command, &prior.command));
            self.reads.push_back(outgoing);
        }
    }

    pub(in crate::view) fn shown_first(&mut self, thread: &ThreadId) {
        let reads = std::mem::take(&mut self.reads);
        let (shown, remaining): (VecDeque<_>, VecDeque<_>) = reads.into_iter().partition(|outgoing| {
            matches!(&outgoing.command, Command::ReplayThread { thread: id, .. } if id == thread)
        });
        self.reads = shown;
        self.reads.extend(remaining);
    }

    pub(super) fn flush(
        &mut self,
        mut send: impl FnMut(&Command, Option<&ThreadId>) -> Result<(), EngineSendError>,
    ) -> Result<(), EngineSendError> {
        while self.sent.len() < OUTSTANDING {
            let next = self.controls.front().or_else(|| self.next_read());
            let Some(next) = next else {
                break;
            };
            match send(&next.command, next.start_id.as_ref()) {
                Err(EngineSendError::Busy) => break,
                Err(error) => return Err(error),
                Ok(()) => self.record_sent(),
            }
        }
        Ok(())
    }

    fn next_read(&self) -> Option<&Outgoing> {
        let next = self.reads.front()?;
        (self.bytes + next.receipt.mib <= READ_MIB).then_some(next)
    }

    fn record_sent(&mut self) {
        if let Some(outgoing) = self.controls.pop_front().or_else(|| self.reads.pop_front())
            && let Some(request) = outgoing.command.request_id()
        {
            let receipt = outgoing.receipt;
            self.bytes += receipt.mib;
            self.sent.insert(request, receipt);
        }
    }

    pub(in crate::view) fn received(&mut self, event: &mut EngineEvent) {
        let Some(receipt) = event
            .request_id()
            .and_then(|request| self.sent.remove(&request))
        else {
            return;
        };
        self.bytes -= receipt.mib;
        if receipt.anonymous
            && let EngineEvent::CommandRejected { request, .. } = event
        {
            *request = None;
        }
    }
}

fn read_cost(command: &Command) -> usize {
    match command {
        Command::ReplayThread { page: Some(_), .. } | Command::ListHarnessCatalogues { .. } => 2,
        Command::ReadPermissionReview { .. } | Command::ReadToolContent { .. } => {
            DECISION_REPLY_MIB
        }
        Command::ListThreads { .. } | Command::ReplayThread { page: None, .. } => READ_MIB,
        _ => 0,
    }
}

fn supersedes(next: &Command, prior: &Command) -> bool {
    match (next, prior) {
        (
            Command::ListThreads {
                include_archived: next,
                ..
            },
            Command::ListThreads {
                include_archived: prior,
                ..
            },
        ) => next == prior,
        (Command::ListHarnessCatalogues { .. }, Command::ListHarnessCatalogues { .. }) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stop(id: u64) -> Command {
        Command::CancelTurn {
            thread: ThreadId::new("shown"),
            request: Some(RequestId(id)),
        }
    }

    fn read(id: u64, thread: &str) -> Command {
        Command::ReplayThread {
            thread: ThreadId::new(thread),
            after: None,
            page: Some(avcode_events::ReplayPage {
                before: None,
                limit: 32,
                forward: true,
            }),
            request: Some(RequestId(id)),
        }
    }

    fn send_ids(queue: &mut Queue) -> Vec<RequestId> {
        let mut sent = Vec::new();
        queue
            .flush(|command, _| {
                sent.extend(command.request_id());
                Ok(())
            })
            .unwrap();
        sent
    }

    #[test]
    fn a_busy_reader_limits_commands_until_receipts_arrive() {
        let mut queue = Queue::default();
        for id in 1..=65 {
            queue.push(stop(id), None, RequestId(id));
        }
        assert_eq!(
            send_ids(&mut queue),
            (1..=48).map(RequestId).collect::<Vec<_>>()
        );
        assert!(send_ids(&mut queue).is_empty());
        queue.received(&mut EngineEvent::TurnStopAccepted {
            thread: None,
            request: RequestId(10),
        });
        assert_eq!(send_ids(&mut queue), [RequestId(49)]);
    }

    #[test]
    fn a_stop_overtakes_catch_up_and_the_shown_thread_replays_first() {
        let mut queue = Queue::default();
        for id in 1..=32 {
            queue.push(read(id, "background"), None, RequestId(id));
        }
        queue.push(read(33, "shown"), None, RequestId(33));
        queue.shown_first(&ThreadId::new("shown"));
        queue.push(stop(34), None, RequestId(34));
        let first = send_ids(&mut queue);
        assert_eq!(first.len(), 13);
        assert_eq!(first[..2], [RequestId(34), RequestId(33)]);
        queue.push(stop(35), None, RequestId(35));
        assert_eq!(send_ids(&mut queue), [RequestId(35)]);
        queue.received(&mut EngineEvent::CommandCompleted {
            request: RequestId(33),
        });
        assert_eq!(send_ids(&mut queue), [RequestId(12)]);
    }

    #[test]
    fn engine_backpressure_keeps_the_command_for_the_next_flush() {
        let mut queue = Queue::default();
        queue.push(stop(1), None, RequestId(1));
        queue.flush(|_, _| Err(EngineSendError::Busy)).unwrap();
        queue.push(stop(2), None, RequestId(2));
        assert_eq!(send_ids(&mut queue), [RequestId(1), RequestId(2)]);
    }
}
