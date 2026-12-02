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

    pub(super) fn verify_pre_prompt_updates(
        &mut self,
        inbox: &mut Inbox,
        names: super::mode::Names,
        held: avcode_events::PermissionMode,
    ) -> Result<(), super::error::Error> {
        let (updates, lost) = inbox.take_mode_updates();
        if lost {
            return Err(super::error::Error::ModeMismatch);
        }
        for params in updates {
            if params["sessionId"] == self.session {
                self.modes
                    .verify_before_prompt(names, held, &params["update"])?;
                if params["update"]["sessionUpdate"] == "config_option_update" {
                    self.choices.update(&params["update"]);
                }
            }
            self.announcements
                .extend(self.subagents.update(&self.session, &params).events);
        }
        Ok(())
    }

    pub(super) fn apply_late(
        &mut self,
        frame: Frame<Value>,
        reporter: Option<&crate::catalogue::Reporter>,
    ) -> Vec<ThreadEvent> {
        match frame {
            Frame::Activity(params) => {
                let update = &params["update"];
                if params["sessionId"] == self.session
                    && update["sessionUpdate"] == "config_option_update"
                {
                    let _ = self.modes.apply_configuration(update);
                    if self.choices.update(update) {
                        self.choices.publish(reporter);
                        return self.choices.reports();
                    }
                }
                self.subagents.update(&self.session, &params).events
            }
            Frame::Overflow => self
                .subagents
                .incomplete(NativeTimelineGapReason::OutputLimit),
            Frame::Disconnected => self
                .subagents
                .incomplete(NativeTimelineGapReason::DriverDisconnected),
        }
    }

    pub(super) fn drain_late(
        &mut self,
        turn: &Turn,
        reporter: Option<&crate::catalogue::Reporter>,
    ) {
        while let Some(frame) = self.connection.late.take() {
            let closed = matches!(frame, Frame::Disconnected);
            for event in self.apply_late(frame, reporter) {
                turn.emit(event);
            }
            if closed {
                break;
            }
        }
    }
}
