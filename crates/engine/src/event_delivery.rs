//! Delivers committed entries without making the writer wait for the app.

use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use avcode_events::{EngineEvent, RejectionKind};
use serde::Serialize;
use tokio::sync::Notify;

pub(crate) const CAPACITY: usize = 512;
const REPLY_CAPACITY: usize = 64;
// One slot each for the lag notice and the latest discovery result.
const UPDATE_CAPACITY: usize = CAPACITY - REPLY_CAPACITY - 2;
const DISCOVERY_BYTES: usize = 64 * 1024;
const UPDATE_BYTES: usize = 16 * 1024 * 1024;
const BYTE_CAPACITY: usize = 32 * 1024 * 1024;
const BUFFER_BYTES: usize = BYTE_CAPACITY - DISCOVERY_BYTES;
const BATCH_LIMIT: usize = 128;

#[derive(Debug, Default)]
struct Queue {
    events: VecDeque<(EngineEvent, usize)>,
    updates: Charge,
    replies: Charge,
    lagged: bool,
    closed: bool,
}

#[derive(Debug, Default)]
struct Delivery {
    senders: AtomicUsize,
    queue: Mutex<Queue>,
    readable: Notify,
}

#[derive(Debug, Default)]
struct Charge {
    count: usize,
    bytes: usize,
}

impl Charge {
    fn fits(&self, size: usize, count: usize, bytes: usize) -> bool {
        self.count < count && self.bytes.saturating_add(size) <= bytes
    }

    fn add(&mut self, size: usize) {
        self.count += 1;
        self.bytes += size;
    }

    fn remove(&mut self, size: usize) {
        self.count -= 1;
        self.bytes -= size;
    }
}

#[derive(PartialEq, Eq)]
enum Kind {
    Update,
    List,
    Discovery,
    Reply,
    Lagged,
}

fn kind(event: &EngineEvent) -> Kind {
    match event {
        EngineEvent::Thread { .. }
        | EngineEvent::ThreadStarted { request: None, .. }
        | EngineEvent::ThreadSummaryChanged { .. }
        | EngineEvent::ThreadDeleted { .. }
        | EngineEvent::ThreadSaveFailed { .. }
        | EngineEvent::HarnessCatalogueChanged { .. }
        | EngineEvent::Unknown => Kind::Update,
        EngineEvent::ThreadList { .. } => Kind::List,
        EngineEvent::DiscoveryFinished { .. } => Kind::Discovery,
        EngineEvent::ThreadStreamLagged => Kind::Lagged,
        EngineEvent::ThreadStarted {
            request: Some(_), ..
        }
        | EngineEvent::ThreadReplay { .. }
        | EngineEvent::ThreadReplayPage { .. }
        | EngineEvent::ToolContent { .. }
        | EngineEvent::PermissionReview { .. }
        | EngineEvent::PromptAccepted { .. }
        | EngineEvent::ModelChoiceAccepted { .. }
        | EngineEvent::TurnStopAccepted { .. }
        | EngineEvent::CommandRejected { .. }
        | EngineEvent::SubtreeStopAccepted { .. }
        | EngineEvent::DelegationCancelled { .. }
        | EngineEvent::HarnessCatalogues { .. }
        | EngineEvent::DelegationResultsDeliveryAccepted { .. } => Kind::Reply,
    }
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
        self.publish_from_writer(event);
    }

    pub(crate) fn publish_from_writer(&self, event: EngineEvent) {
        let size = serialized_size(&event);
        let mut queue = self.0.lock();
        if !queue.closed {
            self.0.offer(&mut queue, event, size);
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

    fn offer(&self, queue: &mut Queue, event: EngineEvent, size: usize) {
        match kind(&event) {
            Kind::Update if queue.lagged => {}
            Kind::Update => self.update(queue, event, size, UPDATE_BYTES),
            Kind::List => self.list(queue, event, size),
            Kind::Discovery if size <= DISCOVERY_BYTES => {
                queue
                    .events
                    .retain(|(event, _)| kind(event) != Kind::Discovery);
                self.push(queue, event, size);
            }
            Kind::Discovery => {
                log::warn!("the discovery result exceeded the engine event size limit");
            }
            Kind::Reply => self.reply(queue, size, event),
            Kind::Lagged => self.lag(queue),
        }
    }

    fn update(&self, queue: &mut Queue, event: EngineEvent, size: usize, byte_limit: usize) {
        let available = (BUFFER_BYTES - queue.replies.bytes).min(byte_limit);
        if queue.updates.fits(size, UPDATE_CAPACITY, available) {
            queue.updates.add(size);
            self.push(queue, event, size);
        } else {
            self.lag(queue);
        }
    }

    fn list(&self, queue: &mut Queue, event: EngineEvent, size: usize) {
        if let EngineEvent::ThreadList { request, .. } = &event
            && size > BUFFER_BYTES
        {
            let rejection = EngineEvent::CommandRejected {
                thread: None,
                request: Some(*request),
                kind: RejectionKind::Storage,
                reason: "The thread list exceeded the engine event size limit.".into(),
            };
            self.reply(queue, serialized_size(&rejection), rejection);
        } else {
            self.update(queue, event, size, BUFFER_BYTES);
        }
    }

    fn reply(&self, queue: &mut Queue, size: usize, event: EngineEvent) {
        if queue.replies.fits(size, REPLY_CAPACITY, BUFFER_BYTES) {
            if queue.updates.bytes + queue.replies.bytes + size > BUFFER_BYTES {
                self.lag(queue);
            }
            queue.replies.add(size);
            self.push(queue, event, size);
        } else {
            log::warn!("a command reply could not be queued; closing the app's event stream");
            self.close_queue(queue);
        }
    }

    fn lag(&self, queue: &mut Queue) {
        queue
            .events
            .retain(|(event, _)| !matches!(kind(event), Kind::Update | Kind::List));
        queue.updates = Charge::default();
        if !queue.lagged {
            queue.lagged = true;
            self.push(queue, EngineEvent::ThreadStreamLagged, 0);
        }
    }

    fn push(&self, queue: &mut Queue, event: EngineEvent, size: usize) {
        queue.events.push_back((event, size));
        self.readable.notify_one();
    }

    fn close(&self) {
        self.close_queue(&mut self.lock());
    }

    fn close_queue(&self, queue: &mut Queue) {
        queue.closed = true;
        self.readable.notify_one();
    }

    fn pop(&self, queue: &mut Queue) -> Option<EngineEvent> {
        let (event, size) = queue.events.pop_front()?;
        match kind(&event) {
            Kind::Update | Kind::List => queue.updates.remove(size),
            Kind::Reply => queue.replies.remove(size),
            Kind::Lagged => queue.lagged = false,
            Kind::Discovery => {}
        }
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

#[cfg(test)]
#[test]
fn a_stalled_reader_keeps_its_reply_and_can_read_again_after_100000_updates() {
    use avcode_events::{DriverSpec, RequestId, ThreadId, ThreadInfo, ThreadSummary};

    let (sender, mut reader) = channel();
    let receipt = EngineEvent::PromptAccepted {
        thread: ThreadId::new("busy"),
        request: RequestId(1),
        seq: avcode_events::Seq::FIRST,
    };
    sender.publish_from_writer(receipt.clone());
    for index in 0..100_000 {
        let summary = ThreadSummary::new(
            ThreadInfo {
                id: ThreadId::new("busy"),
                parent: None,
                driver: DriverSpec::Antigravity,
            },
            format!("Update {index}"),
            index,
        );
        sender.publish_from_writer(EngineEvent::ThreadSummaryChanged { summary });
        let queue = sender.0.lock();
        assert!(queue.events.len() <= CAPACITY);
        assert!(queue.events.iter().map(|(_, size)| size).sum::<usize>() <= BYTE_CAPACITY);
    }
    assert!(
        !sender.0.lock().closed,
        "thread summaries closed the app's event stream"
    );
    sender.publish_from_writer(EngineEvent::ModelChoiceAccepted {
        thread: ThreadId::new("busy"),
        request: RequestId(2),
    });
    assert_eq!(reader.try_recv(), Some(receipt));
    assert_eq!(reader.try_recv(), Some(EngineEvent::ThreadStreamLagged));
    assert!(matches!(
        reader.try_recv(),
        Some(EngineEvent::ModelChoiceAccepted { .. })
    ));
    assert!(reader.try_recv().is_none());
    sender.publish_from_writer(EngineEvent::ThreadList {
        request: RequestId(3),
        threads: vec![],
    });
    assert!(matches!(
        reader.try_recv(),
        Some(EngineEvent::ThreadList {
            request: RequestId(3),
            ..
        })
    ));
}
