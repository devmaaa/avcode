//! The window's clocks, which wake it only when something on screen
//! changes with them.
//!
//! Every label reads one sample of the wall clock ([`Clock::now`]), taken
//! when a clock wakes, so the sidebar, a Recessed Well and the Agents shelf
//! never show two times for one moment. A label that moves by the second
//! says so while it is drawn ([`Clock::shows_seconds`]); the second task
//! then wakes once, takes a new sample and redraws, and parks when no
//! drawn label asked again. A label that changes later (the sidebar's "5m"
//! or a usage window's reset) names the instant ([`Clock::changes_at`]);
//! the deadline task sleeps until the nearest one. Nothing else wakes.

use std::cell::Cell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context as TaskContext, Poll, Waker};
use std::time::Duration;

use gpui_kit::{Context, Task};

use crate::view::WorkspaceView;

/// Wake-ups by cause since start, for the measure code and the checks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Wakes {
    /// The second task woke (a drawn label showed seconds).
    pub(crate) seconds: usize,
    /// The deadline task woke at a label's change.
    pub(crate) deadlines: usize,
    /// The folder probe ran.
    pub(crate) folders: usize,
    /// The folder probe found a folder come or go, and redrew.
    pub(crate) folder_redraws: usize,
    /// Frames drawn (not a wake: what the wakes and input cost).
    pub(crate) frames: usize,
}

/// A flag a task waits on, raised from anywhere on the window's thread.
#[derive(Default)]
pub(crate) struct Signal {
    raised: Cell<bool>,
    waker: Cell<Option<Waker>>,
}

impl Signal {
    pub(crate) fn raise(&self) {
        if !self.raised.replace(true)
            && let Some(waker) = self.waker.take()
        {
            waker.wake();
        }
    }

    /// Waits until raised, and lowers it.
    fn wait(self: &Rc<Self>) -> Wait {
        Wait(Rc::clone(self))
    }
}

struct Wait(Rc<Signal>);

impl Future for Wait {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<()> {
        if self.0.raised.replace(false) {
            Poll::Ready(())
        } else {
            self.0.waker.set(Some(cx.waker().clone()));
            Poll::Pending
        }
    }
}

/// Whichever comes first: `timer` ends (`true`) or `signal` is raised.
struct Race<T> {
    timer: Pin<Box<T>>,
    signal: Rc<Signal>,
}

impl<T: Future> Future for Race<T> {
    type Output = bool;

    fn poll(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<bool> {
        if self.signal.raised.replace(false) {
            return Poll::Ready(false);
        }
        if self.timer.as_mut().poll(cx).is_ready() {
            return Poll::Ready(true);
        }
        self.signal.waker.set(Some(cx.waker().clone()));
        Poll::Pending
    }
}

pub(in crate::view) struct Clock {
    wall: Rc<dyn Fn() -> u64>,
    sample: Cell<u64>,
    seconds: Rc<Signal>,
    nearest: Cell<Option<u64>>,
    armed: Cell<Option<u64>>,
    rearm: Rc<Signal>,
    wakes: Cell<Wakes>,
    _seconds_task: Option<Task<()>>,
    _deadline_task: Option<Task<()>>,
    _folder_task: Option<Task<()>>,
}

/// How often the working folders are looked at again. The probe redraws
/// only when a folder came or went.
const FOLDER_PROBE: Duration = Duration::from_secs(60);

impl Clock {
    pub(in crate::view) fn new(wall: Rc<dyn Fn() -> u64>) -> Self {
        let sample = Cell::new(wall());
        Self {
            wall,
            sample,
            seconds: Rc::default(),
            nearest: Cell::new(None),
            armed: Cell::new(None),
            rearm: Rc::default(),
            wakes: Cell::default(),
            _seconds_task: None,
            _deadline_task: None,
            _folder_task: None,
        }
    }

    /// The time every label of this frame reads.
    pub(in crate::view) fn now(&self) -> u64 {
        self.sample.get()
    }

    /// A drawn label moves by the second: wake in a second.
    pub(in crate::view) fn shows_seconds(&self) {
        self.seconds.raise();
    }

    /// A drawn label changes at `at`: wake then, unless sooner already.
    pub(in crate::view) fn changes_at(&self, at: u64) {
        if at <= self.sample.get() || self.armed.get().is_some_and(|armed| at >= armed) {
            return;
        }
        if self.nearest.get().is_none_or(|nearest| at < nearest) {
            self.nearest.set(Some(at));
            self.rearm.raise();
        }
    }

    /// A frame starts.
    pub(in crate::view) fn frame(&self) {
        self.count(|wakes| wakes.frames += 1);
    }

    /// The folder probe found a change and redraws.
    pub(in crate::view) fn folder_redrew(&self) {
        self.count(|wakes| wakes.folder_redraws += 1);
    }

    pub(in crate::view) fn wakes(&self) -> Wakes {
        self.wakes.get()
    }

    fn count(&self, f: impl FnOnce(&mut Wakes)) {
        let mut wakes = self.wakes.get();
        f(&mut wakes);
        self.wakes.set(wakes);
    }

    fn resample(&self) {
        self.sample.set((self.wall)());
    }
}

impl WorkspaceView {
    /// Starts the window's clocks reading `wall`; a snapshot passes a fixed
    /// or stepped one.
    pub(in crate::view) fn start_clocks(
        &mut self,
        wall: impl Fn() -> u64 + 'static,
        cx: &mut Context<Self>,
    ) {
        let wakes = self.shell.clock.wakes();
        self.shell.clock = Clock::new(Rc::new(wall));
        self.shell.clock.wakes.set(wakes);
        let seconds = Rc::clone(&self.shell.clock.seconds);
        self.shell.clock._seconds_task = Some(cx.spawn(async move |view, cx| {
            loop {
                seconds.wait().await;
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let woke = view.update(cx, |view, cx| {
                    view.shell.clock.count(|wakes| wakes.seconds += 1);
                    view.shell.clock.resample();
                    cx.notify();
                });
                if woke.is_err() {
                    break;
                }
            }
        }));
        let rearm = Rc::clone(&self.shell.clock.rearm);
        self.shell.clock._deadline_task = Some(cx.spawn(async move |view, cx| {
            loop {
                let Ok(wait) = view.update(cx, |view, _| view.shell.clock.arm()) else {
                    break;
                };
                let ended = match wait {
                    Some(wait) => {
                        Race {
                            timer: Box::pin(cx.background_executor().timer(wait)),
                            signal: Rc::clone(&rearm),
                        }
                        .await
                    }
                    // Nothing drawn changes later: sleep until something does.
                    None => {
                        rearm.wait().await;
                        false
                    }
                };
                if ended
                    && view
                        .update(cx, |view, cx| view.deadline_passed(cx))
                        .is_err()
                {
                    break;
                }
            }
        }));
        self.start_folder_probe(cx);
        cx.notify();
    }

    fn start_folder_probe(&mut self, cx: &mut Context<Self>) {
        self.shell.clock._folder_task = Some(cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(FOLDER_PROBE).await;
                let probed = view.update(cx, |view, cx| {
                    view.shell.clock.count(|wakes| wakes.folders += 1);
                    view.check_working_folders(true, cx);
                });
                if probed.is_err() {
                    break;
                }
            }
        }));
    }

    /// The armed instant came: draw again with a new sample. A timer that
    /// ends a moment before the wall clock reaches it waits again instead.
    fn deadline_passed(&mut self, cx: &mut Context<Self>) {
        let clock = &self.shell.clock;
        let now = (clock.wall)();
        if clock.armed.get().is_some_and(|armed| now < armed) {
            return;
        }
        clock.count(|wakes| wakes.deadlines += 1);
        clock.armed.set(None);
        if clock.nearest.get().is_some_and(|nearest| nearest <= now) {
            clock.nearest.set(None);
        }
        clock.resample();
        cx.notify();
    }
}

impl Clock {
    /// Takes the nearest change asked for, and how long until it.
    fn arm(&self) -> Option<Duration> {
        let at = self.nearest.take().or(self.armed.get());
        self.armed.set(at);
        let now = (self.wall)();
        at.map(|at| Duration::from_millis(at.saturating_sub(now)))
    }
}

#[cfg(feature = "snapshots")]
impl WorkspaceView {
    /// The clocks' wake-ups by cause, and the next instant a drawn label
    /// changes, for the off-screen checks and the measure code.
    pub(crate) fn snapshot_clock(&self) -> (Wakes, Option<u64>) {
        let clock = &self.shell.clock;
        (clock.wakes(), clock.nearest.get().or(clock.armed.get()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_change_keeps_the_nearer_one_and_a_nearer_one_rearms() {
        let clock = Clock::new(Rc::new(|| 1_000));
        clock.changes_at(500);
        assert_eq!(clock.nearest.get(), None, "a change already past");
        clock.changes_at(61_000);
        assert!(clock.rearm.raised.get());
        clock.rearm.raised.set(false);
        assert_eq!(clock.arm(), Some(Duration::from_secs(60)));
        clock.changes_at(3_601_000);
        assert!(!clock.rearm.raised.get(), "later than the armed one");
        clock.changes_at(31_000);
        assert!(clock.rearm.raised.get(), "nearer than the armed one");
        assert_eq!(clock.arm(), Some(Duration::from_secs(30)));
    }

    #[test]
    fn a_raised_signal_is_taken_once() {
        let signal = Rc::new(Signal::default());
        signal.raise();
        assert!(signal.raised.get());
        signal.raise();
        let waker = Waker::noop();
        let mut cx = TaskContext::from_waker(waker);
        let mut wait = signal.wait();
        assert!(Pin::new(&mut wait).poll(&mut cx).is_ready());
        let mut again = signal.wait();
        assert!(Pin::new(&mut again).poll(&mut cx).is_pending());
    }
}
