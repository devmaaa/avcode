//! Delivers committed entries without making the writer wait for the app.

use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use avcode_events::{Command, EngineEvent, RejectionKind, RequestId};
use serde::Serialize;
use tokio::sync::Notify;

mod admission;
use admission::{Admissions, Reservation, anonymous_reply};

pub(crate) const CAPACITY: usize = 512;
const REPLY_CAPACITY: usize = 64;
// The app keeps at most 48 commands in flight, with part of its own limit
// reserved for Stop and answers. An opening can publish two replies.
// Leave one slot each for lag, discovery and a capacity notification.
const UPDATE_CAPACITY: usize = CAPACITY - REPLY_CAPACITY - 3;
const DISCOVERY_BYTES: usize = 64 * 1024;
const UPDATE_BYTES: usize = 16 * 1024 * 1024;
const BYTE_CAPACITY: usize = 32 * 1024 * 1024;
const BUFFER_BYTES: usize = BYTE_CAPACITY - DISCOVERY_BYTES;
const CONTROL_REPLY_BYTES: usize = 2 * 1024;
const DATA_REPLY_BYTES: usize = BUFFER_BYTES - REPLY_CAPACITY * CONTROL_REPLY_BYTES;
const BATCH_LIMIT: usize = 128;

#[derive(Debug, Default)]
struct Queue {
    events: VecDeque<(EngineEvent, usize, Kind)>,
    updates: Charge,
    replies: Charge,
    admissions: Admissions,
    backpressured: bool,
    capacity_notice: bool,
    lagged: bool,
    #[cfg(feature = "snapshots")]
    peak: usize,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Update,
    List,
    Discovery,
    Reply,
    Lagged,
    Capacity,
}

fn kind(event: &EngineEvent) -> Kind {
    match event {
        EngineEvent::Thread { .. }
        | EngineEvent::ThreadStarted { request: None, .. }
        | EngineEvent::ThreadSummaryChanged { .. }
        | EngineEvent::ThreadDeleted { .. }
        | EngineEvent::ThreadSaveFailed { .. }
        | EngineEvent::ThreadPreparation { .. }
        | EngineEvent::HarnessCatalogueChanged { .. }
        | EngineEvent::Unknown => Kind::Update,
        EngineEvent::ThreadList { .. } => Kind::List,
        EngineEvent::DiscoveryFinished { .. } => Kind::Discovery,
        EngineEvent::ThreadStreamLagged => Kind::Lagged,
        EngineEvent::CommandCapacityAvailable => Kind::Capacity,
        EngineEvent::ThreadStarted {
            request: Some(_), ..
        }
        | EngineEvent::ThreadReplay { .. }
        | EngineEvent::ThreadReplayPage { .. }
        | EngineEvent::ToolContent { .. }
        | EngineEvent::PermissionReview { .. }
        | EngineEvent::CommandCompleted { .. }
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
    /// Returns whether the command needs to be forwarded to the engine task.
    pub(crate) fn admit(&self, command: &mut Command) -> Result<bool, crate::EngineSendError> {
        let mut queue = self.0.lock();
        if queue.closed {
            return Err(crate::EngineStopped);
        }
        let queued = queue.replies.count;
        match queue.admissions.reserve(command, queued) {
            Some(Reservation::Forward) => Ok(true),
            Some(Reservation::DuplicateWaiting) => Ok(false),
            Some(Reservation::DuplicateReady(request)) => {
                self.0.duplicate_start_reply(&mut queue, request);
                Ok(false)
            }
            None => {
                queue.backpressured = true;
                Err(crate::EngineSendError::Busy)
            }
        }
    }

    pub(crate) fn release_admission(&self, request: Option<RequestId>) {
        let mut queue = self.0.lock();
        queue.admissions.cancel(request);
        self.0.capacity_available(&mut queue);
    }

    pub(crate) fn complete_command(&self, request: Option<RequestId>) {
        let Some(request) = request else {
            return;
        };
        let mut queue = self.0.lock();
        if !queue.closed && queue.admissions.complete_from_log(request) {
            let event = EngineEvent::CommandCompleted { request };
            let size = serialized_size(&event);
            self.0.offer(&mut queue, event, size);
        }
    }

    pub(crate) async fn publish(&self, event: EngineEvent) {
        self.publish_from_writer(event);
    }

    pub(crate) fn publish_from_writer(&self, event: EngineEvent) {
        self.publish_bounded(event);
    }

    pub(crate) fn publish_bounded(&self, event: EngineEvent) -> bool {
        let expects_evidence = matches!(event, EngineEvent::PermissionReview { .. });
        let (event, size) = bounded_evidence_reply(event);
        let mut queue = self.0.lock();
        let was_completion = matches!(event, EngineEvent::CommandCompleted { .. });
        let (event, size) = bounded_reply(event, size, queue.replies.bytes);
        let has_evidence = matches!(event, EngineEvent::PermissionReview { .. })
            && (queue.admissions.expects(event.request_id())
                || queue.has_unreserved_reply_space(size));
        if !queue.closed {
            if !was_completion && matches!(event, EngineEvent::CommandCompleted { .. }) {
                self.0.lag(&mut queue);
            }
            self.0.offer(&mut queue, event, size);
        }
        !queue.closed && (!expects_evidence || has_evidence)
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn snapshot_peak_depth(&self) -> usize {
        let mut queue = self.0.lock();
        let depth = queue.events.len();
        std::mem::replace(&mut queue.peak, depth)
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
        if let Some((anonymous, duplicates)) = queue.admissions.take(&event) {
            let request = event.request_id();
            self.admitted_reply(queue, event, size, anonymous);
            if let Some(request) = request {
                for _ in 0..duplicates {
                    self.duplicate_start_reply(queue, request);
                }
            }
            return;
        }
        match kind(&event) {
            Kind::Update if queue.lagged => {}
            Kind::Update => self.update(queue, event, size, UPDATE_BYTES),
            Kind::List => self.list(queue, event, size),
            Kind::Discovery if size <= DISCOVERY_BYTES => {
                queue.events.retain(|(_, _, kind)| *kind != Kind::Discovery);
                self.push(queue, event, size, Kind::Discovery);
            }
            Kind::Discovery => {
                log::warn!("the discovery result exceeded the engine event size limit");
            }
            Kind::Reply => self.unaddressed_reply(queue, event, size),
            Kind::Lagged => self.lag(queue),
            Kind::Capacity => self.capacity_available(queue),
        }
    }

    fn update(&self, queue: &mut Queue, event: EngineEvent, size: usize, byte_limit: usize) {
        let available = (BUFFER_BYTES - queue.replies.bytes).min(byte_limit);
        if queue.updates.fits(size, UPDATE_CAPACITY, available) {
            queue.updates.add(size);
            let kind = kind(&event);
            self.push(queue, event, size, kind);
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
            let size = serialized_size(&rejection);
            self.unaddressed_reply(queue, rejection, size);
        } else {
            self.update(queue, event, size, BUFFER_BYTES);
        }
    }

    fn admitted_reply(&self, queue: &mut Queue, event: EngineEvent, size: usize, anonymous: bool) {
        let event = if anonymous {
            anonymous_reply(event)
        } else {
            Some(event)
        };
        if let Some(event) = event {
            self.reply(queue, event, size);
        } else {
            self.capacity_available(queue);
        }
    }

    fn unaddressed_reply(&self, queue: &mut Queue, event: EngineEvent, size: usize) {
        if queue.has_unreserved_reply_space(size) {
            self.reply(queue, event, size);
        } else {
            self.lag(queue);
        }
    }

    fn duplicate_start_reply(&self, queue: &mut Queue, request: RequestId) {
        let event = EngineEvent::CommandRejected {
            thread: None,
            request: Some(request),
            kind: RejectionKind::Other,
            reason: "a start with this request id is already pending".into(),
        };
        let size = serialized_size(&event);
        self.reply(queue, event, size);
    }

    fn reply(&self, queue: &mut Queue, event: EngineEvent, size: usize) {
        if queue.updates.bytes + queue.replies.bytes + size > BUFFER_BYTES {
            self.lag(queue);
        }
        queue.replies.add(size);
        self.push(queue, event, size, Kind::Reply);
    }

    fn capacity_available(&self, queue: &mut Queue) {
        if queue.backpressured && !queue.capacity_notice && !queue.closed {
            queue.capacity_notice = true;
            self.push(
                queue,
                EngineEvent::CommandCapacityAvailable,
                0,
                Kind::Capacity,
            );
        }
    }

    fn lag(&self, queue: &mut Queue) {
        queue
            .events
            .retain(|(_, _, kind)| !matches!(kind, Kind::Update | Kind::List));
        queue.updates = Charge::default();
        if !queue.lagged {
            queue.lagged = true;
            self.push(queue, EngineEvent::ThreadStreamLagged, 0, Kind::Lagged);
        }
    }

    fn push(&self, queue: &mut Queue, event: EngineEvent, size: usize, kind: Kind) {
        queue.events.push_back((event, size, kind));
        #[cfg(feature = "snapshots")]
        {
            queue.peak = queue.peak.max(queue.events.len());
        }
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
        let (event, size, kind) = queue.events.pop_front()?;
        match kind {
            Kind::Update | Kind::List => queue.updates.remove(size),
            Kind::Reply => queue.replies.remove(size),
            Kind::Lagged => queue.lagged = false,
            Kind::Capacity => {
                queue.capacity_notice = false;
                queue.backpressured = false;
            }
            Kind::Discovery => {}
        }
        Some(event)
    }
}

impl Queue {
    fn has_unreserved_reply_space(&self, size: usize) -> bool {
        self.replies.fits(
            size,
            REPLY_CAPACITY - self.admissions.reserved(),
            DATA_REPLY_BYTES,
        )
    }
}

fn bounded_reply(event: EngineEvent, size: usize, buffered: usize) -> (EngineEvent, usize) {
    if size <= CONTROL_REPLY_BYTES || size.saturating_add(buffered) <= DATA_REPLY_BYTES {
        return (event, size);
    }
    let Some(request) = event.request_id() else {
        return (event, size);
    };
    let event = match event {
        EngineEvent::ThreadList { .. }
        | EngineEvent::ThreadReplay { .. }
        | EngineEvent::ThreadReplayPage { .. }
        | EngineEvent::PermissionReview { .. }
        | EngineEvent::ToolContent { .. }
        | EngineEvent::HarnessCatalogues { .. } => EngineEvent::CommandRejected {
            thread: reply_thread(&event),
            request: Some(request),
            kind: RejectionKind::Busy,
            reason: "The reply could not be buffered. Retry this read.".into(),
        },
        EngineEvent::CommandRejected { kind, .. } => EngineEvent::CommandRejected {
            thread: reply_thread(&event),
            request: Some(request),
            kind,
            reason: "The engine rejected the command.".into(),
        },
        _ => EngineEvent::CommandCompleted { request },
    };
    let size = serialized_size(&event);
    (event, size)
}

fn reply_thread(event: &EngineEvent) -> Option<avcode_events::ThreadId> {
    let thread = match event {
        EngineEvent::ThreadReplay { thread, .. }
        | EngineEvent::ThreadReplayPage { thread, .. }
        | EngineEvent::PermissionReview { thread, .. }
        | EngineEvent::ToolContent { thread, .. } => Some(thread),
        EngineEvent::CommandRejected { thread, .. } => thread.as_ref(),
        _ => None,
    };
    thread.filter(|id| id.0.len() < 128).cloned()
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

fn bounded_evidence_reply(event: EngineEvent) -> (EngineEvent, usize) {
    let size = serialized_size(&event);
    if size > avcode_events::MAX_DECISION_REPLY_BYTES
        && let EngineEvent::PermissionReview {
            thread, request, ..
        }
        | EngineEvent::ToolContent {
            thread, request, ..
        } = event
    {
        let rejection = EngineEvent::CommandRejected {
            thread: Some(thread),
            request: Some(request),
            kind: RejectionKind::Storage,
            reason: "The saved evidence exceeded the review limit.".into(),
        };
        let size = serialized_size(&rejection);
        (rejection, size)
    } else {
        (event, size)
    }
}

#[cfg(test)]
mod reply_tests;

#[cfg(test)]
#[test]
fn one_oversize_original_is_rejected_without_closing_the_stream() {
    use avcode_events::{RequestId, Seq, ThreadId};

    let (sender, mut events) = channel();
    let thread = ThreadId::new("waiting");
    sender.publish_from_writer(EngineEvent::ToolContent {
        thread: thread.clone(),
        seq: Seq::FIRST,
        request: RequestId(1),
        content: None,
        raw_input: Some("\n".repeat(avcode_events::MAX_DECISION_REPLY_BYTES / 2)),
    });
    assert!(
        matches!(events.try_recv(), Some(EngineEvent::CommandRejected {
        thread: Some(owner), request: Some(RequestId(1)), kind: RejectionKind::Storage, ..
    }) if owner == thread)
    );
    assert!(!sender.0.lock().closed);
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
        assert!(queue.events.iter().map(|(_, size, _)| size).sum::<usize>() <= BYTE_CAPACITY);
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
