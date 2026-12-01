//! Accepts scoped Claude activity without giving it control of a new turn.

use avcode_events::{NativeTimelineGapReason, ThreadEvent};
use serde_json::Value;

use crate::claude::task_completion::TaskCompletion;
use crate::late_frames::{Frame, Receiver};

use super::{History, Translation, Translator, parent_tool};

impl History {
    pub(in crate::claude) fn apply_late(&mut self, frame: Frame<Value>) -> Vec<ThreadEvent> {
        match frame {
            Frame::Activity(frame) => self.native_frame(&frame),
            Frame::Overflow => self.incomplete(NativeTimelineGapReason::OutputLimit),
            Frame::Disconnected => self.incomplete(NativeTimelineGapReason::DriverDisconnected),
        }
    }

    pub(in crate::claude) fn drain_late(&mut self, late: &mut Receiver<Value>) -> Vec<ThreadEvent> {
        let mut events = Vec::new();
        while let Some(frame) = late.take() {
            let closed = matches!(frame, Frame::Disconnected);
            events.extend(self.apply_late(frame));
            if closed {
                break;
            }
        }
        events
    }

    fn native_frame(&mut self, frame: &Value) -> Vec<ThreadEvent> {
        if let Some(task) = TaskCompletion::from_frame(frame) {
            let mut out = Translation::default();
            self.subagents.finish_background(task, &mut out);
            return out.events;
        }
        if !parent_tool(frame).is_some_and(|id| self.subagents.announced(id)) {
            return Vec::new();
        }
        let mut translator = Translator::with_history(std::mem::take(self), "");
        let events = translator
            .translate(frame)
            .events
            .into_iter()
            .filter(|event| {
                matches!(
                    event,
                    ThreadEvent::NativeSubagentEntry { .. } | ThreadEvent::Subagent { .. }
                )
            })
            .collect();
        *self = translator.into_history();
        events
    }

    pub(in crate::claude) fn incomplete(
        &self,
        reason: NativeTimelineGapReason,
    ) -> Vec<ThreadEvent> {
        self.subagents
            .unfinished()
            .map(|id| ThreadEvent::NativeTimelineGap {
                id: id.to_owned(),
                reason,
            })
            .collect()
    }
}
