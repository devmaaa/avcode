//! Bounded delivery of native activity from a harness's idle reader.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use tokio::sync::{Notify, mpsc, watch};

pub(crate) const CAPACITY: usize = 32;

#[derive(Debug)]
pub(crate) struct Sender<T> {
    output: mpsc::Sender<T>,
    overflow: Arc<Overflow>,
}

#[derive(Debug)]
pub(crate) struct Receiver<T> {
    input: mpsc::Receiver<T>,
    overflow: Arc<Overflow>,
}

#[derive(Debug, Default)]
struct Overflow {
    pending: AtomicBool,
    wake: Notify,
    bounded_drop: watch::Sender<bool>,
}

pub(crate) enum Frame<T> {
    Activity(T),
    Overflow,
    Disconnected,
}

pub(crate) fn channel<T>() -> (Sender<T>, Receiver<T>) {
    let (output, input) = mpsc::channel(CAPACITY);
    let overflow = Arc::new(Overflow::default());
    (
        Sender {
            output,
            overflow: overflow.clone(),
        },
        Receiver { input, overflow },
    )
}

impl<T> Sender<T> {
    /// The idle thread task drains this queue even when no turn is open.
    /// Wait before taking a new frame so a new turn can still attach.
    pub(crate) async fn ready(&self) {
        let mut bounded_drop = self.overflow.bounded_drop.subscribe();
        tokio::select! {
            _ = self.output.reserve() => {}
            _ = bounded_drop.wait_for(|allowed| *allowed) => {}
        }
    }

    pub(crate) fn offer(&self, frame: T) {
        self.try_offer(frame);
    }

    pub(crate) fn try_offer(&self, frame: T) -> bool {
        match self.output.try_send(frame) {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Full(_)) => {
                self.overflow.pending.store(true, Ordering::Release);
                self.overflow.wake.notify_one();
                false
            }
            Err(mpsc::error::TrySendError::Closed(_)) => false,
        }
    }
}

/// A control exchange consumes stdin or awaits a reply while the thread
/// cannot collect idle activity. Keep that queue bounded with its loss marker.
pub(crate) struct BoundedDrop(watch::Sender<bool>);

impl Drop for BoundedDrop {
    fn drop(&mut self) {
        self.0.send_replace(false);
    }
}

impl<T> Receiver<T> {
    pub(crate) fn allow_bounded_drop(&self) -> BoundedDrop {
        self.overflow.bounded_drop.send_replace(true);
        BoundedDrop(self.overflow.bounded_drop.clone())
    }

    pub(crate) async fn next(&mut self) -> Frame<T> {
        loop {
            if self.overflow.pending.swap(false, Ordering::AcqRel) {
                return Frame::Overflow;
            }
            tokio::select! {
                biased;
                () = self.overflow.wake.notified() => {},
                frame = self.input.recv() => return frame.map_or(Frame::Disconnected, Frame::Activity),
            }
        }
    }

    pub(crate) fn take(&mut self) -> Option<Frame<T>> {
        if self.overflow.pending.swap(false, Ordering::AcqRel) {
            return Some(Frame::Overflow);
        }
        match self.input.try_recv() {
            Ok(frame) => Some(Frame::Activity(frame)),
            Err(mpsc::error::TryRecvError::Empty) => None,
            Err(mpsc::error::TryRecvError::Disconnected) => Some(Frame::Disconnected),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test(start_paused = true)]
    async fn a_full_idle_queue_waits_for_its_consumer_before_reading_more() {
        let (sender, mut receiver) = channel();
        for frame in 0..CAPACITY {
            sender.offer(frame);
        }
        assert!(
            tokio::time::timeout(Duration::from_secs(1), sender.ready())
                .await
                .is_err()
        );
        assert!(matches!(receiver.take(), Some(Frame::Activity(0))));
        sender.ready().await;
        sender.offer(CAPACITY);
        for expected in 1..=CAPACITY {
            assert!(matches!(receiver.take(), Some(Frame::Activity(frame)) if frame == expected));
        }
        assert!(receiver.take().is_none());
    }

    #[tokio::test]
    async fn a_control_exchange_without_a_consumer_can_use_the_loss_marker() {
        let (sender, mut receiver) = channel();
        for frame in 0..CAPACITY {
            sender.offer(frame);
        }
        let guard = receiver.allow_bounded_drop();
        sender.ready().await;
        sender.offer(CAPACITY);
        drop(guard);
        assert!(matches!(receiver.take(), Some(Frame::Overflow)));
        assert!(matches!(receiver.take(), Some(Frame::Activity(0))));
    }
}
