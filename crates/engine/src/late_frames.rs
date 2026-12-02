//! Bounded delivery of native activity from a harness's idle reader.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use tokio::sync::{Notify, mpsc};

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

impl<T> Receiver<T> {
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
