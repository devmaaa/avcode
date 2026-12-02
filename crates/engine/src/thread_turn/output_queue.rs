//! Preserves driver output ordering across append batches.

use avcode_events::ThreadEvent;
use tokio::sync::mpsc;

use crate::driver::TurnOutput;
use crate::driver::output_budget::Reservation;
use crate::thread_store::MAX_APPEND_BATCH;

/// Holds one lookahead so a chunk batch cannot pass other driver output.
pub(super) struct OutputQueue {
    pub(super) inbox: mpsc::UnboundedReceiver<TurnOutput>,
    pub(super) deferred: Option<TurnOutput>,
}

impl OutputQueue {
    pub(super) async fn recv(&mut self) -> Option<TurnOutput> {
        match self.deferred.take() {
            Some(out) => Some(out),
            None => self.inbox.recv().await,
        }
    }

    pub(super) fn try_recv(&mut self) -> Option<TurnOutput> {
        self.deferred.take().or_else(|| self.inbox.try_recv().ok())
    }

    pub(super) fn ready_chunks(
        &mut self,
        first: ThreadEvent,
    ) -> (Vec<ThreadEvent>, Vec<Reservation>) {
        let mut chunks = vec![first];
        let mut reservations = Vec::new();
        // Batch only consecutive chunks already waiting. Leave other kinds
        // of output in order and never delay a chunk to fill a batch.
        while chunks.len() < MAX_APPEND_BATCH {
            match self.inbox.try_recv() {
                Ok(TurnOutput::Event(event)) if is_chunk(&event) => chunks.push(event),
                Ok(TurnOutput::BoundedEvent(event, reservation)) if is_chunk(&event) => {
                    chunks.push(event);
                    reservations.push(reservation);
                }
                Ok(other) => {
                    self.deferred = Some(other);
                    break;
                }
                Err(_) => break,
            }
        }
        (chunks, reservations)
    }
}

pub(super) fn is_chunk(event: &ThreadEvent) -> bool {
    matches!(
        event,
        ThreadEvent::MessageChunk { .. }
            | ThreadEvent::ThoughtChunk { .. }
            | ThreadEvent::ProposedPlanChunk { .. }
            | ThreadEvent::NativeSubagentEntry {
                item: avcode_events::NativeSubagentItem::MessageChunk { .. }
                    | avcode_events::NativeSubagentItem::ThoughtChunk { .. },
                ..
            }
    )
}
