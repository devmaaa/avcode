//! Test gates placed after the recorder has selected work for this turn.

use std::sync::Mutex;

use tokio::sync::oneshot;

use crate::driver::TurnOutput;

use super::{TurnStop, TurnStops, lock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecorderBoundary {
    Command,
    Permission,
    Question,
}

#[derive(Debug)]
pub(super) struct RecorderGate {
    at: RecorderBoundary,
    reached: oneshot::Sender<()>,
    resume: oneshot::Receiver<()>,
}

pub(super) type RecorderGateSlot = Mutex<Option<RecorderGate>>;

impl TurnStops {
    pub(crate) fn gate_recorder(
        &self,
        at: RecorderBoundary,
    ) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
        let (ready, reached) = oneshot::channel();
        let (resume, wait) = oneshot::channel();
        *lock(&self.2) = Some(RecorderGate {
            at,
            reached: ready,
            resume: wait,
        });
        (reached, resume)
    }
}

impl TurnStop {
    pub(crate) async fn wait_at_selected_question(&self, output: &TurnOutput) {
        if matches!(
            output,
            TurnOutput::Question(_) | TurnOutput::AsyncQuestion(_)
        ) {
            self.wait_at_recorder(RecorderBoundary::Question).await;
        }
    }

    pub(crate) async fn wait_at_recorder(&self, at: RecorderBoundary) {
        let gate = {
            let mut slot = lock(&self.registry.2);
            if slot.as_ref().is_some_and(|gate| gate.at == at) {
                slot.take()
            } else {
                None
            }
        };
        if let Some(gate) = gate {
            let _ = gate.reached.send(());
            let _ = gate.resume.await;
        }
    }
}
