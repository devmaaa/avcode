//! Bounds live delivery. The log can repair any dropped streaming chunks.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use avcode_events::{EngineEvent, NativeSubagentItem, ThreadEvent};
use tokio::sync::Notify;

pub(crate) const CAPACITY: usize = 512;
const BATCH_LIMIT: usize = 128;

#[derive(Debug, Default)]
struct Queue {
    events: VecDeque<EngineEvent>,
    lagged: bool,
    closed: bool,
}

#[derive(Debug, Default)]
struct Delivery {
    senders: AtomicUsize,
    queue: Mutex<Queue>,
    readable: Notify,
    writable: Notify,
    writer_ready: Condvar,
}

#[derive(Debug)]
pub(crate) struct EventSender(Arc<Delivery>);

/// The stream of engine events. It can be awaited from any executor.
#[derive(Debug)]
pub struct EngineEvents(Arc<Delivery>);

pub(crate) fn channel() -> (EventSender, EngineEvents) {
    let delivery = Arc::new(Delivery {
        senders: AtomicUsize::new(1),
        ..Delivery::default()
    });
    (EventSender(Arc::clone(&delivery)), EngineEvents(delivery))
}

impl Clone for EventSender {
    fn clone(&self) -> Self {
        self.0.senders.fetch_add(1, Ordering::Relaxed);
        Self(self.0.clone())
    }
}

impl Drop for EventSender {
    fn drop(&mut self) {
        if self.0.senders.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.0.close();
        }
    }
}

impl EventSender {
    pub(crate) async fn publish(&self, event: EngineEvent) {
        let mut event = Some(event);
        loop {
            let writable = self.0.writable.notified();
            if self.0.offer(&mut self.0.lock(), &mut event) {
                return;
            }
            writable.await;
        }
    }

    // Only the dedicated storage thread publishes synchronously.
    pub(crate) fn publish_from_writer(&self, event: EngineEvent) {
        let mut event = Some(event);
        let mut queue = self.0.lock();
        while !self.0.offer(&mut queue, &mut event) {
            queue = self
                .0
                .writer_ready
                .wait(queue)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }

    pub(crate) fn close(&self) {
        self.0.close();
    }
}

impl Delivery {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn offer(&self, queue: &mut Queue, event: &mut Option<EngineEvent>) -> bool {
        if queue.closed {
            return true;
        }
        if event.as_ref().is_some_and(replayable_chunk)
            && (queue.lagged || queue.events.len() >= CAPACITY - 1)
        {
            if !queue.lagged {
                if queue.events.len() == CAPACITY {
                    return false;
                }
                queue.lagged = true;
                queue.events.push_back(EngineEvent::ThreadStreamLagged);
                self.readable.notify_one();
            }
            return true;
        }
        if queue.events.len() == CAPACITY {
            return false;
        }
        if let Some(event) = event.take() {
            queue.events.push_back(event);
            self.readable.notify_one();
        }
        true
    }

    fn close(&self) {
        let mut queue = self.lock();
        queue.closed = true;
        self.readable.notify_one();
        self.wake_senders();
    }

    fn pop(&self, queue: &mut Queue) -> Option<EngineEvent> {
        let event = queue.events.pop_front()?;
        if event == EngineEvent::ThreadStreamLagged {
            queue.lagged = false;
        }
        self.wake_senders();
        Some(event)
    }

    fn wake_senders(&self) {
        self.writable.notify_waiters();
        self.writer_ready.notify_all();
    }
}

impl EngineEvents {
    /// Waits for an event, or returns `None` once the engine has stopped.
    pub async fn recv(&mut self) -> Option<EngineEvent> {
        loop {
            {
                let mut queue = self.0.lock();
                if queue.closed || !queue.events.is_empty() {
                    return self.0.pop(&mut queue);
                }
            }
            self.0.readable.notified().await;
        }
    }

    /// Takes the next engine event if one is waiting.
    pub fn try_recv(&mut self) -> Option<EngineEvent> {
        self.0.pop(&mut self.0.lock())
    }

    /// Waits for an event, then takes up to one batch for an app redraw.
    pub async fn recv_batch(&mut self) -> Option<Vec<EngineEvent>> {
        let mut batch = vec![self.recv().await?];
        let mut queue = self.0.lock();
        while batch.len() < BATCH_LIMIT {
            let Some(event) = self.0.pop(&mut queue) else {
                break;
            };
            batch.push(event);
        }
        Some(batch)
    }
}

impl Drop for EngineEvents {
    fn drop(&mut self) {
        self.0.close();
    }
}

fn replayable_chunk(event: &EngineEvent) -> bool {
    matches!(
        event,
        EngineEvent::Thread { entry, .. } if matches!(entry.event,
            ThreadEvent::MessageChunk { .. }
            | ThreadEvent::ThoughtChunk { .. }
            | ThreadEvent::NativeSubagentEntry {
                item: NativeSubagentItem::MessageChunk { .. } | NativeSubagentItem::ThoughtChunk { .. }, ..
            }
        )
    )
}
