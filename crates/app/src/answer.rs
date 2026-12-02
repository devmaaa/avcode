//! One answer from a worker thread. The window awaits it without holding
//! a thread, so a bounded wait can end while the worker is stuck; code
//! allowed to block (platform shutdown, tests) waits for it instead.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

struct Slot<T> {
    value: Option<T>,
    closed: bool,
    waker: Option<Waker>,
}

struct Shared<T> {
    slot: Mutex<Slot<T>>,
    ready: Condvar,
}

impl<T> Shared<T> {
    fn lock(&self) -> MutexGuard<'_, Slot<T>> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The worker's end: answers once, or says by being dropped that no
/// answer will come.
pub(crate) struct Reply<T>(Arc<Shared<T>>);

/// The asker's end.
pub(crate) struct Answer<T>(Arc<Shared<T>>);

pub(crate) fn channel<T>() -> (Reply<T>, Answer<T>) {
    let shared = Arc::new(Shared {
        slot: Mutex::new(Slot {
            value: None,
            closed: false,
            waker: None,
        }),
        ready: Condvar::new(),
    });
    (Reply(Arc::clone(&shared)), Answer(shared))
}

impl<T> Reply<T> {
    pub(crate) fn send(self, value: T) {
        self.0.lock().value = Some(value);
    }
}

impl<T> Drop for Reply<T> {
    fn drop(&mut self) {
        let waker = {
            let mut slot = self.0.lock();
            slot.closed = true;
            slot.waker.take()
        };
        self.0.ready.notify_all();
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl<T> Answer<T> {
    /// Blocks until answered; `None` when no answer will come.
    pub(crate) fn wait(self) -> Option<T> {
        let mut slot = self.0.lock();
        loop {
            if let Some(value) = slot.value.take() {
                return Some(value);
            }
            if slot.closed {
                return None;
            }
            slot = self
                .0
                .ready
                .wait(slot)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

impl<T> Future for Answer<T> {
    type Output = Option<T>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<T>> {
        let mut slot = self.0.lock();
        if let Some(value) = slot.value.take() {
            return Poll::Ready(Some(value));
        }
        if slot.closed {
            return Poll::Ready(None);
        }
        slot.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_arrives_once_and_a_dropped_reply_says_none() {
        let (reply, answer) = channel();
        let worker = std::thread::spawn(move || reply.send(7));
        assert_eq!(answer.wait(), Some(7));
        worker.join().unwrap();
        let (reply, answer) = channel::<u8>();
        drop(reply);
        assert_eq!(answer.wait(), None);
    }

    #[test]
    fn a_pending_answer_wakes_its_task() {
        let (reply, mut answer) = channel();
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        assert!(Pin::new(&mut answer).poll(&mut cx).is_pending());
        reply.send("saved");
        assert_eq!(
            Pin::new(&mut answer).poll(&mut cx),
            Poll::Ready(Some("saved"))
        );
    }
}
