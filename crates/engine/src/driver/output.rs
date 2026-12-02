//! The driver's output and silence clock share one hold.

use avcode_events::{ThreadEvent, ToolOutputRetention};
use tokio::time::Instant;

use super::output_budget::{Charge, SAVING_NOTICE_DELAY};
use super::{Turn, TurnOutput};
use crate::event_delivery::serialized_size;
use crate::thread_log::retained_output::tool_update;

impl Turn {
    /// Wait before reading the next frame, alongside the exchange's control
    /// branches. A Stop lets the exchange read through to the hard cap.
    pub async fn output_ready(&self) {
        let Some(budget) = &self.output_budget else {
            return;
        };
        let mut clock = budget.watch();
        loop {
            if self.is_cancelled() {
                budget.stop();
                return;
            }
            let held_since = clock.borrow_and_update().held_since;
            let Some(start) = held_since else { return };
            tokio::select! {
                biased;
                () = self.cancelled() => {
                    budget.stop();
                    return;
                }
                _ = clock.changed() => {}
                () = tokio::time::sleep_until(start + SAVING_NOTICE_DELAY),
                    if !budget.saving_noted() => {
                    if budget.note_saving() {
                        self.output_notice("avcode is still saving output.");
                    }
                }
            }
        }
    }

    pub(crate) fn allow_stop_output(&self) {
        if let Some(budget) = &self.output_budget {
            budget.stop();
        }
    }

    pub(crate) fn silence_now(&self) -> Instant {
        self.output_budget
            .as_ref()
            .map_or_else(Instant::now, super::OutputBudget::now)
    }

    pub(crate) async fn silence_until(&self, deadline: Option<Instant>) {
        if let Some(budget) = &self.output_budget {
            budget.until(deadline).await;
        } else {
            super::progress::until(deadline).await;
        }
    }

    pub(crate) fn note_incomplete_output(&self, text: &str) {
        if self
            .output_budget
            .as_ref()
            .is_none_or(super::OutputBudget::note_incomplete)
        {
            self.output_notice(text);
        }
    }

    /// Queues one frame's translation in order. For an over-cap translation,
    /// keep the prefix and name the loss, then let the protocol continue.
    pub(crate) fn emit_frame(&self, events: impl IntoIterator<Item = ThreadEvent>) {
        let mut frame = Charge::default();
        for event in events {
            if self.output.is_closed() {
                break;
            }
            let output = if let Some(budget) = &self.output_budget {
                let size = serialized_size(&event) + retained_size(&event);
                frame = frame.add(size);
                if budget.frame_exceeds_cap(frame) {
                    if budget.note_incomplete() {
                        self.output_notice(
                            "avcode could only save part of a harness output frame. Its output is incomplete.",
                        );
                    }
                    break;
                }
                let Some(reservation) = budget.reserve(size, self.is_cancelled()) else {
                    if !budget.forced() && budget.note_incomplete() {
                        self.output_notice("avcode could not save all the translated output.");
                    }
                    break;
                };
                TurnOutput::BoundedEvent(event, reservation)
            } else {
                TurnOutput::Event(event)
            };
            let _ = self.output.send(output);
        }
    }

    fn output_notice(&self, text: &str) {
        let _ = self
            .output
            .send(TurnOutput::Event(ThreadEvent::EngineNotice {
                text: text.to_owned(),
            }));
    }
}

fn retained_size(event: &ThreadEvent) -> usize {
    let Some((_, update)) = tool_update(event) else {
        return 0;
    };
    match &update.retention {
        Some(ToolOutputRetention::Terminal(content)) => serialized_size(content),
        Some(ToolOutputRetention::Edit(edit)) => serialized_size(edit.as_ref()),
        None => 0,
    }
}
