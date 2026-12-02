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
    Notice(Box<ThreadEvent>),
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
            for event in expired
                .native_gaps(NativeTimelineGapReason::OutputLimit)
                .into_iter()
                .chain(expired.settle_background())
            {
                turn.emit(event);
            }
        }
        self.0.push_back(translator.retire());
    }

    pub(super) fn route(&mut self, message: &Message) -> Option<Vec<ThreadEvent>> {
        let Message::Notification { method, params } = message else {
            return None;
        };
        if method == "thread/closed" {
            let thread = super::protocol::identity(params, "threadId")?;
            return Some(
                self.0
                    .iter_mut()
                    .filter(|translator| translator.owns_thread(thread))
                    .flat_map(Translator::drain_background)
                    .collect(),
            );
        }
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
            Frame::Activity(Activity::Notice(notice)) => vec![*notice],
            Frame::Overflow => self.lost(NativeTimelineGapReason::OutputLimit),
            Frame::Disconnected => self.lost(NativeTimelineGapReason::DriverDisconnected),
        }
    }

    fn lost(&mut self, reason: NativeTimelineGapReason) -> Vec<ThreadEvent> {
        let mut events = self.gaps(reason);
        events.extend(self.settle_background());
        events
    }

    pub(super) fn settle_background(&mut self) -> Vec<ThreadEvent> {
        self.0
            .iter_mut()
            .flat_map(|translator| translator.drain_background())
            .collect()
    }

    pub(super) fn gaps(&self, reason: NativeTimelineGapReason) -> Vec<ThreadEvent> {
        self.0
            .iter()
            .flat_map(|translator| translator.native_gaps(reason))
            .collect()
    }
}

impl Connection {
    pub(super) fn close_reports(&mut self, turn: &Turn) {
        self.drain_late(turn);
        turn.close_async_questions();
        for event in self
            .async_questions
            .close()
            .into_iter()
            .chain(self.retired.settle_background())
        {
            turn.emit(event);
        }
    }

    pub(super) fn late_async_offer(
        &mut self,
        frame: &Frame<Activity>,
    ) -> Option<super::async_questions::RetiredOffer> {
        let Frame::Activity(Activity::Protocol(message)) = frame else {
            return None;
        };
        self.async_questions.changed_late(message, None)
    }

    pub(super) fn drain_late(&mut self, turn: &Turn) {
        while let Some(frame) = self.late.take() {
            let closed = matches!(frame, Frame::Disconnected);
            if let Some(offer) = self.late_async_offer(&frame) {
                offer.publish(turn);
            }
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
        method.as_str(), "hook/completed" | "thread/closed" | "thread/started" | "turn/started" | "turn/completed" | "turn/plan/updated" | "error"
    ))
}

pub(super) fn thread_closed(frame: &Frame<Activity>, thread: Option<&str>) -> bool {
    matches!(frame, Frame::Activity(Activity::Protocol(Message::Notification { method, params }))
        if method == "thread/closed" && thread.is_some() && super::protocol::identity(params, "threadId") == thread)
}
