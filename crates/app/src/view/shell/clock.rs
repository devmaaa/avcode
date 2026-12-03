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
//! the deadline task sleeps until the nearest one, but only while the
//! window is focused: an unfocused window drops its deadline and takes a
//! new sample when it is focused again ([`WorkspaceView::clock_focus`]).
//! Nothing else wakes; the working folders are looked at on a real cause
//! (`folders.rs`), not on a timer.

use std::cell::Cell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context as TaskContext, Poll, Waker};
use std::time::Duration;

use gpui_kit::{Context, IntoElement, Styled as _, Task, canvas};

use crate::view::WorkspaceView;

/// Wake-ups by cause since start, for the measure code and the checks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Wakes {
    /// The second task woke (a drawn label showed seconds).
    pub(crate) seconds: usize,
    /// The deadline task woke at a label's change.
    pub(crate) deadlines: usize,
    /// The working folders were looked at.
    pub(crate) folders: usize,
    /// A look at the folders found one come or go, and redrew.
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

/// The deadline the window waits for, shared with the marker painted last
/// in each frame, which sets it from the labels that frame drew.
#[derive(Default)]
struct Alarm {
    nearest: Cell<Option<u64>>,
    armed: Cell<Option<u64>>,
    rearm: Rc<Signal>,
    /// The nearest change named by a label drawn in this frame.
    drawn: Cell<Option<u64>>,
    /// A focused frame is collecting its labels.
    collecting: Cell<bool>,
}

impl Alarm {
    /// The frame was painted: wait for the nearest change a drawn label
    /// named, and for nothing a label no longer drawn (a hidden sidebar,
    /// another tab) asked for earlier.
    fn frame_end(&self) {
        let drawn = self.drawn.take();
        if !self.collecting.replace(false) {
            return;
        }
        if drawn != self.nearest.get().or(self.armed.get()) {
            self.nearest.set(drawn);
            self.armed.set(None);
            self.rearm.raise();
        }
    }
}

pub(in crate::view) struct Clock {
    wall: Rc<dyn Fn() -> u64>,
    sample: Cell<u64>,
    seconds: Rc<Signal>,
    alarm: Rc<Alarm>,
    wakes: Cell<Wakes>,
    /// The window is focused: only then does a label's change wake it.
    focused: Cell<bool>,
    _seconds_task: Option<Task<()>>,
    _deadline_task: Option<Task<()>>,
}

impl Clock {
    pub(in crate::view) fn new(wall: Rc<dyn Fn() -> u64>) -> Self {
        let sample = Cell::new(wall());
        Self {
            wall,
            sample,
            seconds: Rc::default(),
            alarm: Rc::default(),
            wakes: Cell::default(),
            focused: Cell::new(false),
            _seconds_task: None,
            _deadline_task: None,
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

    /// A drawn label changes at `at`: wake then, unless sooner already or
    /// the window is not focused.
    pub(in crate::view) fn changes_at(&self, at: u64) {
        if !self.focused.get() || at <= self.sample.get() {
            return;
        }
        let drawn = &self.alarm.drawn;
        drawn.set(Some(drawn.get().map_or(at, |drawn| drawn.min(at))));
        if self.alarm.armed.get().is_some_and(|armed| at >= armed) {
            return;
        }
        if self.alarm.nearest.get().is_none_or(|nearest| at < nearest) {
            self.alarm.nearest.set(Some(at));
            self.alarm.rearm.raise();
        }
    }

    /// A frame starts: its labels are collected anew.
    pub(in crate::view) fn frame(&self) {
        self.count(|wakes| wakes.frames += 1);
        self.alarm.drawn.set(None);
        self.alarm.collecting.set(self.focused.get());
    }

    /// Painted last in the window: ends the frame's collection of labels.
    pub(in crate::view) fn frame_marker(&self) -> impl IntoElement {
        let alarm = Rc::clone(&self.alarm);
        canvas(|_, _, _| {}, move |_, (), _, _| alarm.frame_end())
            .absolute()
            .size_0()
    }

    /// The working folders are looked at.
    pub(in crate::view) fn folders_looked(&self) {
        self.count(|wakes| wakes.folders += 1);
    }

    /// A look at the folders found a change and redraws.
    pub(in crate::view) fn folder_redrew(&self) {
        self.count(|wakes| wakes.folder_redraws += 1);
    }

    /// The window gains or loses focus. Losing it drops the deadline, so
    /// the deadline task sleeps until a focused frame names one again;
    /// gaining it takes a new sample, so every label is current on return.
    /// Whether the clock changed what labels read.
    fn focus(&self, focused: bool) -> bool {
        if self.focused.replace(focused) == focused {
            return false;
        }
        if focused {
            self.resample();
        } else {
            self.alarm.nearest.set(None);
            self.alarm.armed.set(None);
            self.alarm.rearm.raise();
        }
        focused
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
        let (wakes, focused) = (self.shell.clock.wakes(), self.shell.clock.focused.get());
        self.shell.clock = Clock::new(Rc::new(wall));
        self.shell.clock.wakes.set(wakes);
        self.shell.clock.focused.set(focused);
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
        let rearm = Rc::clone(&self.shell.clock.alarm.rearm);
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
        cx.notify();
    }

    /// The window gained or lost focus. On return every label is drawn
    /// again from a new sample and the working folders are looked at, so
    /// nothing that stood still while the person was away reads stale.
    pub(in crate::view) fn clock_focus(&mut self, focused: bool, cx: &mut Context<Self>) {
        if self.shell.clock.focus(focused) {
            self.check_working_folders(true, cx);
            cx.notify();
        }
    }

    /// The armed instant came: draw again with a new sample. A timer that
    /// ends a moment before the wall clock reaches it waits again instead.
    fn deadline_passed(&mut self, cx: &mut Context<Self>) {
        let clock = &self.shell.clock;
        let now = (clock.wall)();
        if clock.alarm.armed.get().is_some_and(|armed| now < armed) {
            return;
        }
        clock.count(|wakes| wakes.deadlines += 1);
        clock.alarm.armed.set(None);
        if clock
            .alarm
            .nearest
            .get()
            .is_some_and(|nearest| nearest <= now)
        {
            clock.alarm.nearest.set(None);
        }
        clock.resample();
        cx.notify();
    }
}

impl Clock {
    /// Takes the nearest change asked for, and how long until it.
    fn arm(&self) -> Option<Duration> {
        let at = self.alarm.nearest.take().or(self.alarm.armed.get());
        self.alarm.armed.set(at);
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
        (
            clock.wakes(),
            clock.alarm.nearest.get().or(clock.alarm.armed.get()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_change_keeps_the_nearer_one_and_a_nearer_one_rearms() {
        let clock = Clock::new(Rc::new(|| 1_000));
        clock.focused.set(true);
        clock.changes_at(500);
        assert_eq!(clock.alarm.nearest.get(), None, "a change already past");
        clock.changes_at(61_000);
        assert!(clock.alarm.rearm.raised.get());
        clock.alarm.rearm.raised.set(false);
        assert_eq!(clock.arm(), Some(Duration::from_secs(60)));
        clock.changes_at(3_601_000);
        assert!(!clock.alarm.rearm.raised.get(), "later than the armed one");
        clock.changes_at(31_000);
        assert!(clock.alarm.rearm.raised.get(), "nearer than the armed one");
        assert_eq!(clock.arm(), Some(Duration::from_secs(30)));
    }

    #[test]
    fn only_a_focused_window_waits_for_a_label() {
        let wall = Rc::new(Cell::new(1_000));
        let now = Rc::clone(&wall);
        let clock = Clock::new(Rc::new(move || now.get()));
        clock.changes_at(61_000);
        assert_eq!(clock.arm(), None, "an unfocused window names no deadline");
        assert!(clock.focus(true));
        clock.changes_at(61_000);
        assert_eq!(clock.arm(), Some(Duration::from_secs(60)));
        clock.alarm.rearm.raised.set(false);
        assert!(!clock.focus(false));
        assert!(
            clock.alarm.rearm.raised.get(),
            "losing focus wakes the deadline task"
        );
        assert_eq!(clock.arm(), None, "and it then sleeps with nothing armed");
        wall.set(3_600_000);
        assert!(clock.focus(true));
        assert_eq!(clock.now(), 3_600_000, "focus again reads the time anew");
        assert!(!clock.focus(true), "a second focus changes nothing");
    }

    #[test]
    fn a_label_no_longer_drawn_drops_its_deadline() {
        let clock = Clock::new(Rc::new(|| 1_000));
        assert!(clock.focus(true));
        clock.frame();
        clock.changes_at(61_000);
        clock.alarm.frame_end();
        assert_eq!(clock.arm(), Some(Duration::from_secs(60)));
        // The sidebar is hidden: the next frame draws no label.
        clock.alarm.rearm.raised.set(false);
        clock.frame();
        clock.alarm.frame_end();
        assert!(clock.alarm.rearm.raised.get(), "the deadline task is told");
        assert_eq!(clock.arm(), None, "nothing drawn, nothing armed");
        // A later label alone is drawn: the earlier deadline gives way.
        clock.frame();
        clock.changes_at(3_601_000);
        clock.alarm.frame_end();
        assert_eq!(clock.arm(), Some(Duration::from_secs(3_600)));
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
