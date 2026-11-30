//! Retains proven Codex native ancestry after the root turn stops reading.

use std::collections::VecDeque;

use avcode_events::{NativeTimelineGapReason, ThreadEvent};

use crate::{driver::Turn, late_frames::Frame};

use super::{connection::Connection, protocol::Message, translate::Translator};

const RETAINED_TURNS: usize = 32;

#[derive(Default)]
pub(super) struct Retired(VecDeque<Translator>);

pub(super) enum Activity {
    Protocol(Message),
    Notice(ThreadEvent),
}

pub(super) fn outside_notice(method: &str) -> Option<ThreadEvent> {
    super::approval::outside_notice(
        method,
        avcode_events::ToolCallId::new(format!("codex:outside:{}", uuid::Uuid::new_v4())),
    )
}

impl Retired {
    pub(super) fn remember(&mut self, translator: Translator, turn: &Turn) {
        if self.0.len() == RETAINED_TURNS
            && let Some(expired) = self.0.pop_front()
        {
            for event in expired.native_gaps(NativeTimelineGapReason::OutputLimit) {
                turn.emit(event);
            }
        }
        self.0.push_back(translator.retire());
    }

    pub(super) fn route(&mut self, message: &Message) -> Option<Vec<ThreadEvent>> {
        let Message::Notification { method, params } = message else {
            return None;
        };
        self.0
            .iter_mut()
            .rev()
            .find_map(|translator| translator.late_notification(method, params))
    }

    pub(super) fn apply(&mut self, frame: Frame<Activity>) -> Vec<ThreadEvent> {
        match frame {
            Frame::Activity(Activity::Protocol(message)) => {
                self.route(&message).unwrap_or_default()
            }
            Frame::Activity(Activity::Notice(notice)) => vec![notice],
            Frame::Overflow => self.gaps(NativeTimelineGapReason::OutputLimit),
            Frame::Disconnected => self.gaps(NativeTimelineGapReason::DriverDisconnected),
        }
    }

    pub(super) fn gaps(&self, reason: NativeTimelineGapReason) -> Vec<ThreadEvent> {
        self.0
            .iter()
            .flat_map(|translator| translator.native_gaps(reason))
            .collect()
    }
}

impl Connection {
    pub(super) fn drain_late(&mut self, turn: &Turn) {
        while let Some(frame) = self.late.take() {
            let closed = matches!(frame, Frame::Disconnected);
            for event in self.retired.apply(frame) {
                turn.emit(event);
            }
            if closed {
                break;
            }
        }
    }
}

pub(super) fn candidate(message: &Message) -> bool {
    matches!(message, Message::Notification { method, .. } if method.starts_with("item/") || matches!(
        method.as_str(), "thread/started" | "turn/started" | "turn/completed" | "turn/plan/updated" | "error"
    ))
}
