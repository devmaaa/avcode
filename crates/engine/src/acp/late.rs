//! Translates ACP updates that cannot belong to the current prompt.

use avcode_events::{NativeTimelineGapReason, ThreadEvent};
use serde_json::Value;

use crate::driver::Turn;
use crate::late_frames::Frame;

use super::{Live, connection::Inbox};

impl Live {
    pub(super) fn collect_mode_updates(&mut self, inbox: &mut Inbox) {
        let (updates, lost) = inbox.take_mode_updates();
        for params in updates {
            self.announcements
                .extend(self.subagents.update(&self.session, &params).events);
        }
        if lost {
            self.announcements.extend(
                self.subagents
                    .incomplete(NativeTimelineGapReason::OutputLimit),
            );
        }
    }

    pub(super) fn apply_late(&mut self, frame: Frame<Value>) -> Vec<ThreadEvent> {
        match frame {
            Frame::Activity(params) => self.subagents.update(&self.session, &params).events,
            Frame::Overflow => self
                .subagents
                .incomplete(NativeTimelineGapReason::OutputLimit),
            Frame::Disconnected => self
                .subagents
                .incomplete(NativeTimelineGapReason::DriverDisconnected),
        }
    }

    pub(super) fn drain_late(&mut self, turn: &Turn) {
        while let Some(frame) = self.connection.late.take() {
            let closed = matches!(frame, Frame::Disconnected);
            for event in self.apply_late(frame) {
                turn.emit(event);
            }
            if closed {
                break;
            }
        }
    }
}
