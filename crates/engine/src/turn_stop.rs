//! Routes Stop to a specific admitted or pending turn even during a save.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use avcode_events::{Command, RequestId, StopOrigin, ThreadId, TurnId};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

#[cfg(test)]
mod recorder_gate;
#[cfg(test)]
pub(crate) use recorder_gate::RecorderBoundary;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum StopTarget {
    Thread(ThreadId),
    Start(RequestId),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StopAnswer {
    #[default]
    Idle,
    Finishing,
    Accepted {
        cohort: Option<TurnId>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Starting,
    Pending,
    Running,
    Stopping,
    Finishing,
    Ended,
}

#[derive(Debug)]
struct Signal {
    state: Mutex<SignalState>,
    requested: watch::Sender<Option<Instant>>,
    cancelled: watch::Sender<bool>,
}

#[derive(Debug)]
struct SignalState {
    phase: Phase,
    cohort: Option<TurnId>,
    origin: Option<StopOrigin>,
}

type Targets = HashMap<StopTarget, Vec<Weak<Signal>>>;

#[derive(Clone, Debug, Default)]
pub(crate) struct TurnStops(
    Arc<Mutex<Targets>>,
    #[cfg(test)] Arc<Mutex<Option<EndGate>>>,
    #[cfg(test)] Arc<recorder_gate::RecorderGateSlot>,
);

#[derive(Debug)]
pub(crate) struct TurnStop {
    registry: TurnStops,
    targets: Vec<StopTarget>,
    signal: Arc<Signal>,
}

pub(crate) struct TurnEndCommit(Arc<Signal>, #[cfg(test)] Arc<Mutex<Option<EndGate>>>);

#[cfg(test)]
#[derive(Debug)]
struct EndGate {
    after: bool,
    reached: tokio::sync::oneshot::Sender<()>,
    release: std::sync::mpsc::Receiver<()>,
}

impl TurnEndCommit {
    pub(crate) fn saved(&self) {
        #[cfg(test)]
        self.wait_at_gate(false);
        lock(&self.0.state).phase = Phase::Ended;
        #[cfg(test)]
        self.wait_at_gate(true);
    }

    #[cfg(test)]
    fn wait_at_gate(&self, after: bool) {
        let gate = {
            let mut gate = lock(&self.1);
            if gate.as_ref().is_some_and(|gate| gate.after == after) {
                gate.take()
            } else {
                None
            }
        };
        if let Some(gate) = gate {
            let _ = gate.reached.send(());
            let _ = gate.release.recv();
        }
    }
}

pub(crate) struct Incoming {
    pub(crate) command: Command,
    pub(crate) turn: Option<TurnStop>,
    pub(crate) stop_answer: StopAnswer,
    pub(crate) start_id: Option<ThreadId>,
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fixture_permission: bool,
}

impl TurnStops {
    #[cfg(test)]
    pub(crate) fn gate_end(
        &self,
        after: bool,
    ) -> (
        tokio::sync::oneshot::Receiver<()>,
        std::sync::mpsc::Sender<()>,
    ) {
        let (reached, waiting) = tokio::sync::oneshot::channel();
        let (release, ready) = std::sync::mpsc::channel();
        *lock(&self.1) = Some(EndGate {
            after,
            reached,
            release: ready,
        });
        (waiting, release)
    }

    #[cfg(test)]
    pub(crate) fn driver_has_returned(&self, thread: &ThreadId) -> bool {
        lock(&self.0)
            .get(&StopTarget::Thread(thread.clone()))
            .into_iter()
            .flatten()
            .filter_map(Weak::upgrade)
            .any(|signal| matches!(lock(&signal.state).phase, Phase::Finishing | Phase::Ended))
    }

    pub(crate) fn send(
        &self,
        sender: &mpsc::UnboundedSender<Incoming>,
        command: Command,
        start_id: Option<ThreadId>,
    ) -> Result<(), crate::EngineSendError> {
        let mut targets = lock(&self.0);
        let (turn, stop_answer) = match &command {
            Command::SendPrompt { thread, .. } => {
                (self.person_prompt(&mut targets, thread), StopAnswer::Idle)
            }
            Command::StartThread {
                request,
                initial_prompt,
                ..
            } => {
                let target = StopTarget::Start(*request);
                let duplicate = targets
                    .get(&target)
                    .into_iter()
                    .flatten()
                    .filter_map(Weak::upgrade)
                    .any(|signal| lock(&signal.state).phase != Phase::Ended);
                let turn = (!duplicate).then(|| {
                    let turn = self.add(&mut targets, target, None);
                    if initial_prompt.is_none() {
                        lock(&turn.signal.state).phase = Phase::Starting;
                    }
                    turn
                });
                (turn, StopAnswer::Idle)
            }
            Command::CancelTurn { thread, .. } => {
                (None, stop(&targets, &StopTarget::Thread(thread.clone())))
            }
            Command::CancelStartThread { start, .. } => {
                (None, stop(&targets, &StopTarget::Start(*start)))
            }
            _ => (None, StopAnswer::Idle),
        };
        let sent = sender.send(Incoming {
            command,
            turn,
            stop_answer,
            start_id,
            #[cfg(any(test, feature = "test-support"))]
            fixture_permission: false,
        });
        drop(targets);
        sent.map_err(|_| crate::EngineStopped)
    }

    pub(crate) fn register(&self, thread: &ThreadId) -> TurnStop {
        self.register_for_cohort(thread, None)
    }

    pub(crate) fn register_for_cohort(
        &self,
        thread: &ThreadId,
        cohort: Option<TurnId>,
    ) -> TurnStop {
        self.add(
            &mut lock(&self.0),
            StopTarget::Thread(thread.clone()),
            cohort,
        )
    }

    fn person_prompt(&self, targets: &mut Targets, thread: &ThreadId) -> Option<TurnStop> {
        let target = StopTarget::Thread(thread.clone());
        let busy = targets
            .get(&target)
            .into_iter()
            .flatten()
            .filter_map(Weak::upgrade)
            .any(|signal| {
                matches!(
                    lock(&signal.state).phase,
                    Phase::Pending | Phase::Running | Phase::Stopping
                )
            });
        (!busy).then(|| self.add(targets, target, None))
    }

    fn add(&self, targets: &mut Targets, target: StopTarget, cohort: Option<TurnId>) -> TurnStop {
        let signal = Arc::new(Signal {
            state: Mutex::new(SignalState {
                phase: Phase::Pending,
                cohort,
                origin: None,
            }),
            requested: watch::Sender::new(None),
            cancelled: watch::Sender::new(false),
        });
        targets
            .entry(target.clone())
            .or_default()
            .push(Arc::downgrade(&signal));
        TurnStop {
            registry: self.clone(),
            targets: vec![target],
            signal,
        }
    }
}

fn stop(targets: &Targets, target: &StopTarget) -> StopAnswer {
    let mut answer = StopAnswer::Idle;
    for signal in targets
        .get(target)
        .into_iter()
        .flatten()
        .filter_map(Weak::upgrade)
    {
        match signal.stop(StopOrigin::Person) {
            accepted @ StopAnswer::Accepted { cohort: Some(_) } => answer = accepted,
            accepted @ StopAnswer::Accepted { cohort: None }
                if !matches!(answer, StopAnswer::Accepted { .. }) =>
            {
                answer = accepted;
            }
            StopAnswer::Finishing if answer == StopAnswer::Idle => answer = StopAnswer::Finishing,
            _ => {}
        }
    }
    answer
}

impl Signal {
    fn stop(&self, origin: StopOrigin) -> StopAnswer {
        let mut state = lock(&self.state);
        match state.phase {
            Phase::Pending | Phase::Running => {
                state.phase = Phase::Stopping;
                state.origin = Some(origin);
                let requested = Instant::now();
                // The recorder can settle pending decisions as soon as it sees
                // the request. Its cancellation check must already see it.
                self.cancelled.send_replace(true);
                self.requested.send_replace(Some(requested));
            }
            Phase::Stopping => {}
            Phase::Finishing => return StopAnswer::Finishing,
            Phase::Starting | Phase::Ended => return StopAnswer::Idle,
        }
        StopAnswer::Accepted {
            cohort: state.cohort,
        }
    }
}

impl TurnStop {
    pub(crate) fn bind_thread(&mut self, thread: &ThreadId) {
        let target = StopTarget::Thread(thread.clone());
        lock(&self.registry.0)
            .entry(target.clone())
            .or_default()
            .push(Arc::downgrade(&self.signal));
        self.targets.push(target);
    }

    pub(crate) fn begin(&self, turn: TurnId) -> bool {
        let mut state = lock(&self.signal.state);
        if state.phase != Phase::Pending {
            return false;
        }
        state.cohort.get_or_insert(turn);
        state.phase = Phase::Running;
        true
    }

    pub(crate) fn finish(&self) -> bool {
        let mut state = lock(&self.signal.state);
        let cancelled = state.phase == Phase::Stopping;
        state.phase = Phase::Finishing;
        cancelled
    }

    pub(crate) fn stop(&self, origin: StopOrigin) {
        self.signal.stop(origin);
    }

    pub(crate) fn origin(&self) -> Option<StopOrigin> {
        lock(&self.signal.state).origin
    }

    pub(crate) fn cancelled(&self) -> bool {
        *self.signal.cancelled.borrow()
    }

    pub(crate) fn running(&self) -> bool {
        lock(&self.signal.state).phase == Phase::Running
    }

    pub(crate) fn driver_signal(&self) -> watch::Receiver<bool> {
        self.signal.cancelled.subscribe()
    }

    pub(crate) fn requests(&self) -> watch::Receiver<Option<Instant>> {
        self.signal.requested.subscribe()
    }

    pub(crate) fn end_commit(&self) -> TurnEndCommit {
        TurnEndCommit(
            self.signal.clone(),
            #[cfg(test)]
            self.registry.1.clone(),
        )
    }
}

impl Drop for TurnStop {
    fn drop(&mut self) {
        let weak = Arc::downgrade(&self.signal);
        let mut targets = lock(&self.registry.0);
        for target in &self.targets {
            if let Some(signals) = targets.get_mut(target) {
                signals.retain(|signal| !signal.ptr_eq(&weak));
                if signals.is_empty() {
                    targets.remove(target);
                }
            }
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
