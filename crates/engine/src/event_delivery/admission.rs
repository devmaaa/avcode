//! Reserves room for completions before accepting work from the app.

use std::collections::HashMap;

use avcode_events::{Command, EngineEvent, RequestId};

use super::{EventSender, REPLY_CAPACITY};

#[derive(Debug, Default)]
pub(super) struct Admissions {
    waiting: HashMap<RequestId, Pending>,
    reserved: usize,
    anonymous: u64,
    unaddressed: usize,
}

#[derive(Clone, Copy, Debug)]
struct Pending {
    slots: usize,
    anonymous: bool,
    acknowledged_by_log: bool,
    opening: bool,
    opened: bool,
    duplicate_starts: usize,
}

pub(super) enum Reservation {
    Forward,
    DuplicateWaiting,
    DuplicateReady(RequestId),
}

impl EventSender {
    /// Releases the reservation for a save failure when the caller asked only
    /// for thread events.
    pub(crate) fn discard_implicit_reply(&self, request: RequestId) -> bool {
        let mut queue = self.0.lock();
        if queue
            .admissions
            .waiting
            .get(&request)
            .is_none_or(|pending| !pending.anonymous)
        {
            return false;
        }
        queue.admissions.cancel(Some(request));
        self.0.capacity_available(&mut queue);
        true
    }
}

impl Admissions {
    pub(super) fn reserve(&mut self, command: &mut Command, queued: usize) -> Option<Reservation> {
        let opening = matches!(command, Command::StartThread { .. });
        let provided = command.request_id();
        let occupied = self.reserved() + queued;
        if let Some(request) = provided
            && let Some(pending) = self.waiting.get_mut(&request)
        {
            if !opening || !pending.opening || occupied == REPLY_CAPACITY {
                return None;
            }
            if pending.opened {
                return Some(Reservation::DuplicateReady(request));
            }
            pending.duplicate_starts += 1;
            self.reserved += 1;
            return Some(Reservation::DuplicateWaiting);
        }
        let slots = if matches!(
            command,
            Command::StartThread {
                initial_prompt: Some(_),
                ..
            }
        ) {
            2
        } else {
            1
        };
        if occupied + slots > REPLY_CAPACITY {
            return None;
        }
        let request = if let Some(id) = provided {
            id
        } else {
            let id = self.next_anonymous();
            if !command.supply_request_id(id) {
                self.unaddressed += 1;
                return Some(Reservation::Forward);
            }
            id
        };
        self.waiting.insert(
            request,
            Pending {
                slots,
                anonymous: provided.is_none(),
                acknowledged_by_log: acknowledged_by_log(command),
                opening,
                opened: false,
                duplicate_starts: 0,
            },
        );
        self.reserved += slots;
        Some(Reservation::Forward)
    }

    fn next_anonymous(&mut self) -> RequestId {
        loop {
            self.anonymous = self.anonymous.wrapping_add(1);
            let candidate = RequestId(u64::MAX - self.anonymous);
            if !self.waiting.contains_key(&candidate) {
                return candidate;
            }
        }
    }

    pub(super) fn reserved(&self) -> usize {
        self.reserved + self.unaddressed
    }

    pub(super) fn complete_from_log(&self, request: RequestId) -> bool {
        self.waiting
            .get(&request)
            .is_some_and(|pending| pending.acknowledged_by_log)
    }

    pub(super) fn expects(&self, request: Option<RequestId>) -> bool {
        request.is_some_and(|request| self.waiting.contains_key(&request))
    }

    pub(super) fn unaddressed_handled(&mut self) {
        self.unaddressed = self.unaddressed.saturating_sub(1);
    }

    pub(super) fn cancel(&mut self, request: Option<RequestId>) {
        if let Some(request) = request {
            if let Some(pending) = self.waiting.remove(&request) {
                self.reserved -= pending.slots + pending.duplicate_starts;
            }
        } else {
            self.unaddressed_handled();
        }
    }

    /// Consumes a reserved slot and releases duplicate starts after the original result.
    pub(super) fn take(&mut self, event: &EngineEvent) -> Option<(bool, usize)> {
        let request = event.request_id()?;
        let pending = self.waiting.get_mut(&request)?;
        let anonymous = pending.anonymous;
        let duplicate_starts = std::mem::take(&mut pending.duplicate_starts);
        self.reserved -= duplicate_starts;
        if pending.slots == 2 && matches!(event, EngineEvent::ThreadStarted { .. }) {
            pending.slots = 1;
            pending.opened = true;
            self.reserved -= 1;
        } else {
            self.cancel(Some(request));
        }
        Some((anonymous, duplicate_starts))
    }
}

fn acknowledged_by_log(command: &Command) -> bool {
    matches!(
        command,
        Command::AnswerPermission { .. }
            | Command::AnswerQuestion { .. }
            | Command::SetPermissionMode { .. }
            | Command::RenameThread { .. }
            | Command::SetThreadPinned { .. }
            | Command::SetThreadArchived { .. }
            | Command::DeleteThread { .. }
            | Command::MarkThreadRead { .. }
            | Command::MarkThreadUnread { .. }
            | Command::RebindWorkingFolder { .. }
    )
}

/// Keeps the public stream behaviour for a caller who asked for no receipt.
pub(super) fn anonymous_reply(mut event: EngineEvent) -> Option<EngineEvent> {
    match &mut event {
        EngineEvent::TurnStopAccepted { .. }
        | EngineEvent::PromptAccepted { .. }
        | EngineEvent::ModelChoiceAccepted { .. }
        | EngineEvent::CommandCompleted { .. } => return None,
        EngineEvent::ThreadReplay { request, .. }
        | EngineEvent::ThreadReplayPage { request, .. }
        | EngineEvent::CommandRejected { request, .. }
        | EngineEvent::SubtreeStopAccepted { request, .. }
        | EngineEvent::DelegationCancelled { request, .. }
        | EngineEvent::DelegationResultsDeliveryAccepted { request, .. } => *request = None,
        _ => {}
    }
    Some(event)
}
