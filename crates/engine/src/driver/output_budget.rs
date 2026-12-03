//! Charges translated output through the recorder's active write batch.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;

// Per process, stdout is bounded by the pipe, the 8 KiB read buffer, one
// frame (at most 1 MiB on the wire), the 16-frame queue and the high mark
// plus one frame's translation. Stop can read through to the hard cap.
const HIGH: Charge = Charge::new(2048, 4 * 1024 * 1024);
const LOW: Charge = Charge::new(512, 1024 * 1024);
const HARD: Charge = Charge::new(8192, 16 * 1024 * 1024);

#[derive(Clone, Copy, Debug)]
struct Marks {
    high: Charge,
    low: Charge,
    hard: Charge,
}

impl Default for Marks {
    fn default() -> Self {
        Self {
            high: HIGH,
            low: LOW,
            hard: HARD,
        }
    }
}

pub(super) const SAVING_NOTICE_DELAY: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Charge {
    events: usize,
    bytes: usize,
}

impl Charge {
    const fn new(events: usize, bytes: usize) -> Self {
        Self { events, bytes }
    }

    pub(super) fn add(self, bytes: usize) -> Self {
        Self::new(self.events + 1, self.bytes.saturating_add(bytes))
    }

    pub(super) fn exceeds(self, mark: Self) -> bool {
        self.events > mark.events || self.bytes > mark.bytes
    }

    fn reaches(self, mark: Self) -> bool {
        self.events >= mark.events || self.bytes >= mark.bytes
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flow {
    Read,
    Hold,
    ForceStop,
}

fn decide(charge: Charge, marks: Marks, held: bool, stopping: bool) -> Flow {
    if stopping {
        return if charge.reaches(marks.hard) {
            Flow::ForceStop
        } else {
            Flow::Read
        };
    }
    if (held && charge.exceeds(marks.low)) || charge.reaches(marks.high) {
        Flow::Hold
    } else {
        Flow::Read
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct OutputBudget(Arc<Budget>);

#[derive(Debug, Default)]
struct Budget {
    marks: Marks,
    state: Mutex<State>,
    changed: watch::Sender<Clock>,
}

#[cfg(feature = "test-support")]
#[expect(
    clippy::print_stderr,
    reason = "prints the test-support storage measurement"
)]
impl Drop for Budget {
    fn drop(&mut self) {
        if std::env::var_os("AVCODE_MEASURE_TOOL_OUTPUT").is_some()
            && let Ok(state) = self.state.get_mut()
        {
            eprintln!(
                "Peak outstanding: {} events, {} encoded bytes",
                state.peak.events, state.peak.bytes
            );
        }
    }
}

#[derive(Debug, Default)]
struct State {
    charge: Charge,
    clock: Clock,
    stopping: bool,
    forced: bool,
    incomplete: bool,
    saving_notice: bool,
    #[cfg(any(test, feature = "test-support"))]
    peak: Charge,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Clock {
    pub(super) held_since: Option<Instant>,
    paused: Duration,
    forced: bool,
}

impl Clock {
    pub(super) fn now(self) -> Instant {
        self.held_since.unwrap_or_else(Instant::now) - self.paused
    }

    pub(super) fn deadline(self, deadline: Option<Instant>) -> Option<Instant> {
        if self.held_since.is_some() {
            None
        } else {
            deadline.map(|at| at + self.paused)
        }
    }
}

#[derive(Debug)]
pub(crate) struct Reservation {
    budget: OutputBudget,
    size: usize,
}

impl OutputBudget {
    pub(super) fn frame_exceeds_cap(&self, frame: Charge) -> bool {
        frame.exceeds(self.0.marks.hard)
    }

    #[cfg(test)]
    pub(crate) fn with_frame_event_cap(events: usize) -> Self {
        Self(Arc::new(Budget {
            marks: Marks {
                hard: Charge::new(events, HARD.bytes),
                ..Marks::default()
            },
            state: Mutex::default(),
            changed: watch::Sender::default(),
        }))
    }

    pub(super) fn reserve(&self, size: usize, stopping: bool) -> Option<Reservation> {
        let mut state = self.state();
        state.stopping |= stopping;
        let next = state.charge.add(size);
        let Marks { high, hard, .. } = self.0.marks;
        if state.stopping && next.exceeds(hard) {
            state.forced = true;
        }
        // A frame may cross the high mark. The one-frame allowance also
        // bounds callers of the synchronous, single-event driver interface.
        if state.forced
            || next.exceeds(Charge::new(
                high.events + hard.events,
                high.bytes + hard.bytes,
            ))
        {
            self.update(&mut state);
            return None;
        }
        state.charge = next;
        #[cfg(any(test, feature = "test-support"))]
        {
            state.peak.events = state.peak.events.max(next.events);
            state.peak.bytes = state.peak.bytes.max(next.bytes);
        }
        self.update(&mut state);
        Some(Reservation {
            budget: self.clone(),
            size,
        })
    }

    pub(super) fn now(&self) -> Instant {
        self.0.changed.borrow().now()
    }

    pub(super) async fn until(&self, deadline: Option<Instant>) {
        let mut clock = self.watch();
        loop {
            let deadline = clock.borrow_and_update().deadline(deadline);
            tokio::select! {
                biased;
                _ = clock.changed() => {}
                () = super::progress::until(deadline) => return,
            }
        }
    }

    pub(crate) async fn after_silence(budget: Option<&Self>, duration: Duration) {
        if let Some(budget) = budget {
            budget.until(Some(budget.now() + duration)).await;
        } else {
            tokio::time::sleep(duration).await;
        }
    }

    pub(super) fn stop(&self) {
        let mut state = self.state();
        state.stopping = true;
        self.update(&mut state);
    }

    pub(super) fn watch(&self) -> watch::Receiver<Clock> {
        self.0.changed.subscribe()
    }

    pub(crate) fn forced(&self) -> bool {
        self.0.changed.borrow().forced
    }

    pub(crate) async fn wait_forced(&self) {
        let _ = self.watch().wait_for(|clock| clock.forced).await;
    }

    #[cfg(test)]
    pub(crate) fn peak(&self) -> (usize, usize) {
        let peak = self.state().peak;
        (peak.events, peak.bytes)
    }

    pub(super) fn note_incomplete(&self) -> bool {
        !std::mem::replace(&mut self.state().incomplete, true)
    }

    pub(super) fn saving_noted(&self) -> bool {
        self.state().saving_notice
    }

    pub(super) fn note_saving(&self) -> bool {
        !std::mem::replace(&mut self.state().saving_notice, true)
    }

    fn update(&self, state: &mut State) {
        let now = Instant::now();
        let flow = decide(
            state.charge,
            self.0.marks,
            state.clock.held_since.is_some(),
            state.stopping,
        );
        match flow {
            Flow::Hold => {
                state.clock.held_since.get_or_insert(now);
            }
            Flow::Read | Flow::ForceStop => {
                if let Some(start) = state.clock.held_since.take() {
                    state.clock.paused += now - start;
                }
            }
        }
        state.forced |= flow == Flow::ForceStop;
        state.clock.forced = state.forced;
        self.0.changed.send_if_modified(|clock| {
            if *clock == state.clock {
                return false;
            }
            *clock = state.clock;
            true
        });
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut state = self.budget.state();
        state.charge.events -= 1;
        state.charge.bytes -= self.size;
        self.budget.update(&mut state);
    }
}

#[cfg(test)]
mod tests;
