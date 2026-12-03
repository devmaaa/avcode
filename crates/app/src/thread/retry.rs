//! Which prompt opened a turn, and whether sending it again in one action
//! is safe: only for the thread's latest turn, opened by the person, when
//! the engine says the harness never started (a launch failure) and the
//! loaded log shows nothing in the turn. Not loaded means not known.

use avcode_events::TurnFailure;

use super::{Item, Thread, replay::HistoryNotice};

/// What a turn's ending may offer for sending its prompt again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Retry<'a> {
    /// One-click Retry sends this prompt.
    Offer(&'a str),
    /// The turn ran a tool or answered before it ended: sending the same
    /// prompt again could repeat what it did. Restore the prompt instead.
    Acted,
    /// Nothing says the harness never started: it may have acted without
    /// a word reaching the log, or part of the log could not be read.
    /// Restore the prompt instead.
    Unknown,
    /// An older turn, or one avcode opened: nothing to send in one action.
    None,
}

impl Thread {
    /// The person's prompt that opened the turn holding `item`; none when
    /// avcode opened that turn (a delegation wake, for instance).
    pub(crate) fn turn_prompt(&self, item: usize) -> Option<&str> {
        let prompts = self.timeline.prompts();
        let at = *prompts.get(
            prompts
                .partition_point(|&prompt| prompt < item)
                .checked_sub(1)?,
        )?;
        let Some(Item::User { text }) = self.items.get(at) else {
            return None;
        };
        let opened_later = self
            .items
            .get(at + 1..item)?
            .iter()
            .any(|item| matches!(item, Item::Engine { .. }));
        (!opened_later).then_some(text)
    }

    /// Whether no turn opened after the item at `index`.
    pub(crate) fn in_latest_turn(&self, index: usize) -> bool {
        self.items.get(index + 1..).is_some_and(|later| {
            !later
                .iter()
                .any(|item| matches!(item, Item::User { .. } | Item::Engine { .. }))
        })
    }

    /// What the ending at `end` may offer to send its turn's prompt again.
    pub(crate) fn retry(&self, end: usize) -> Retry<'_> {
        if !self.in_latest_turn(end) {
            return Retry::None;
        }
        let never_started = matches!(
            self.items.get(end),
            Some(Item::TurnEnd {
                failure: Some(
                    TurnFailure::DiscoveryStale
                        | TurnFailure::SelectionChanged
                        | TurnFailure::UpdateNeeded
                ),
                ..
            })
        );
        let mut unknown = !never_started;
        for item in self.items.get(..end).unwrap_or_default().iter().rev() {
            match item {
                Item::User { .. } if unknown => return Retry::Unknown,
                Item::User { text } => return Retry::Offer(text),
                Item::Engine { .. } | Item::TurnEnd { .. } => return Retry::None,
                Item::Tool(_)
                | Item::Message { .. }
                | Item::Permission { .. }
                | Item::Question { .. }
                | Item::Subagent { .. }
                | Item::Delegation(_)
                | Item::Plan(_)
                | Item::HistoryNotice(HistoryNotice::Retried) => return Retry::Acted,
                // An entry that could not be read may have been work.
                Item::HistoryNotice(_) => unknown = true,
                _ => {}
            }
        }
        Retry::None
    }
}

#[cfg(test)]
mod tests {
    use avcode_events::{
        DelegationId, EngineMessageSource, Seq, StopReason, ThreadEvent, ThreadId, ThreadLogEntry,
        ToolCall, ToolCallId, ToolKind, TurnFailure, WakeId,
    };

    use super::*;

    fn thread(events: Vec<ThreadEvent>) -> Thread {
        let mut thread = Thread::new(ThreadId::new("thread"));
        for (index, event) in events.into_iter().enumerate() {
            thread.apply(&ThreadLogEntry {
                seq: Seq(index as u64 + 1),
                time_ms: 0,
                event,
            });
        }
        thread
    }

    fn prompt(text: &str) -> ThreadEvent {
        ThreadEvent::UserMessage { text: text.into() }
    }

    fn failed() -> ThreadEvent {
        ThreadEvent::TurnEnd {
            reason: StopReason::Failed,
            failure: None,
            detail: Some("The harness exited.".into()),
            stop_origin: None,
        }
    }

    /// A failure the engine met before the harness started.
    fn not_started(failure: TurnFailure) -> ThreadEvent {
        ThreadEvent::TurnEnd {
            reason: StopReason::Failed,
            failure: Some(failure),
            detail: Some("The harness could not be started.".into()),
            stop_origin: None,
        }
    }

    fn completed() -> ThreadEvent {
        ThreadEvent::TurnEnd {
            reason: StopReason::Completed,
            failure: None,
            detail: None,
            stop_origin: None,
        }
    }

    fn wake() -> ThreadEvent {
        ThreadEvent::EngineMessage {
            text: "Results are in.".into(),
            source: EngineMessageSource::DelegationResults {
                wake: WakeId("wake".into()),
                delegations: vec![DelegationId("delegation".into())],
            },
        }
    }

    fn last_end(thread: &Thread) -> usize {
        thread.items().len() - 1
    }

    #[test]
    fn retry_is_offered_only_for_a_latest_quiet_turn_the_person_opened() {
        let tool = ThreadEvent::ToolCall(ToolCall::new(
            ToolCallId::new("migrate"),
            "Run the migration",
            ToolKind::Execute,
        ));
        let reply = ThreadEvent::MessageChunk {
            text: "Started.".into(),
        };
        let stale = || not_started(TurnFailure::DiscoveryStale);
        let cases = [
            (vec![prompt("Try it"), stale()], Retry::Offer("Try it")),
            (
                vec![prompt("Pick"), not_started(TurnFailure::SelectionChanged)],
                Retry::Offer("Pick"),
            ),
            (
                vec![prompt("Update"), not_started(TurnFailure::UpdateNeeded)],
                Retry::Offer("Update"),
            ),
            (vec![prompt("Run it"), tool.clone(), failed()], Retry::Acted),
            (vec![prompt("Say it"), reply, failed()], Retry::Acted),
            (vec![prompt("Run it"), tool, stale()], Retry::Acted),
            // The harness may have acted without a word reaching the log.
            (vec![prompt("Quiet"), failed()], Retry::Unknown),
            (
                vec![prompt("Signed out"), not_started(TurnFailure::SignIn)],
                Retry::Unknown,
            ),
            // An entry between the prompt and the end could not be read.
            (
                vec![
                    prompt("Big"),
                    ThreadEvent::LogEntryTooLarge {
                        original_bytes: 400_000,
                    },
                    stale(),
                ],
                Retry::Unknown,
            ),
            (
                vec![prompt("Lost"), ThreadEvent::LogEntryUnreadable, stale()],
                Retry::Unknown,
            ),
            (
                vec![prompt("Done"), completed(), wake(), failed()],
                Retry::None,
            ),
        ];
        for (events, expected) in cases {
            let thread = thread(events);
            assert_eq!(thread.retry(last_end(&thread)), expected);
        }
    }

    #[test]
    fn an_older_failed_turn_offers_no_one_click_retry() {
        let thread = thread(vec![
            prompt("First"),
            failed(),
            prompt("Second"),
            completed(),
        ]);
        let first_end = thread
            .items()
            .iter()
            .position(|item| matches!(item, Item::TurnEnd { .. }))
            .unwrap_or_default();
        assert_eq!(thread.retry(first_end), Retry::None);
        assert_eq!(thread.turn_prompt(first_end), Some("First"));
    }

    #[test]
    fn a_wake_turn_restores_no_earlier_prompt() {
        let thread = thread(vec![prompt("Done"), completed(), wake(), failed()]);
        assert_eq!(thread.turn_prompt(last_end(&thread)), None);
    }
}
