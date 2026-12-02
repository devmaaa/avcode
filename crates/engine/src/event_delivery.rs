//! Delivers committed entries without making the writer wait for the app.

use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use avcode_events::{EngineEvent, NativeSubagentItem, ThreadEvent};
use serde::Serialize;
use tokio::sync::Notify;

pub(crate) const CAPACITY: usize = 512;
const BYTE_CAPACITY: usize = 32 * 1024 * 1024;
const LIVE_CAPACITY: usize = CAPACITY - 64;
const LIVE_BYTE_CAPACITY: usize = 16 * 1024 * 1024;
const BATCH_LIMIT: usize = 128;

#[derive(Debug, Default)]
struct Queue {
    events: VecDeque<(EngineEvent, usize)>,
    bytes: usize,
    lagged: bool,
    closed: bool,
}

#[derive(Debug, Default)]
struct Delivery {
    senders: AtomicUsize,
    queue: Mutex<Queue>,
    readable: Notify,
    writable: Notify,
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
        let size = serialized_size(&event);
        let mut event = Some(event);
        if size > BYTE_CAPACITY {
            self.0.overflow(&mut self.0.lock());
            return;
        }
        loop {
            let writable = self.0.writable.notified();
            tokio::pin!(writable);
            writable.as_mut().enable();
            if self.0.offer(&mut self.0.lock(), &mut event, size) {
                return;
            }
            writable.await;
        }
    }

    // Preserve commit order, including snapshots and command replies. If the
    // app exhausts even their reserve, end its stream instead of losing one
    // of those events or stalling all storage operations behind it.
    pub(crate) fn publish_from_writer(&self, event: EngineEvent) {
        let size = serialized_size(&event);
        let mut event = Some(event);
        let mut queue = self.0.lock();
        if !self.0.offer(&mut queue, &mut event, size) {
            self.0.overflow(&mut queue);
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

    fn offer(&self, queue: &mut Queue, event: &mut Option<EngineEvent>, size: usize) -> bool {
        if queue.closed {
            return true;
        }
        let bytes = queue.bytes.saturating_add(size);
        let live = matches!(event, Some(EngineEvent::Thread { .. }));
        if live
            && (queue.events.len() >= LIVE_CAPACITY
                || bytes > LIVE_BYTE_CAPACITY
                || (queue.lagged && event.as_ref().is_some_and(replayable_chunk)))
        {
            if !queue.lagged {
                if queue.events.len() == CAPACITY {
                    return false;
                }
                queue.lagged = true;
                queue.events.push_back((EngineEvent::ThreadStreamLagged, 0));
                self.readable.notify_one();
            }
            return true;
        }
        if queue.events.len() == CAPACITY || bytes > BYTE_CAPACITY {
            return false;
        }
        if let Some(event) = event.take() {
            queue.events.push_back((event, size));
            queue.bytes = bytes;
            self.readable.notify_one();
        }
        true
    }

    fn close(&self) {
        self.close_queue(&mut self.lock());
    }

    fn overflow(&self, queue: &mut Queue) {
        if !queue.closed {
            log::warn!("the app exhausted the engine event queue; closing its event stream");
            self.close_queue(queue);
        }
    }

    fn close_queue(&self, queue: &mut Queue) {
        queue.closed = true;
        self.readable.notify_one();
        self.writable.notify_waiters();
    }

    fn pop(&self, queue: &mut Queue) -> Option<EngineEvent> {
        let (event, size) = queue.events.pop_front()?;
        queue.bytes -= size;
        if event == EngineEvent::ThreadStreamLagged {
            queue.lagged = false;
        }
        self.writable.notify_waiters();
        Some(event)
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

pub(crate) fn serialized_size(value: &impl Serialize) -> usize {
    #[derive(Default)]
    struct Size(usize);

    impl Write for Size {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0 = self.0.saturating_add(bytes.len());
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let mut size = Size::default();
    serde_json::to_writer(&mut size, value).map_or(usize::MAX, |()| size.0)
}
