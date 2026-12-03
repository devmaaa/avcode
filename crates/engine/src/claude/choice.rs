//! Passes a thread's model choice to a live Claude Code process through its
//! own control requests: `set_model` for the model and `apply_flag_settings`
//! with `effortLevel` for the reasoning level. Both apply to this process
//! only; the person's settings files are left alone.

use crate::driver::Turn;
use avcode_events::{ModelChoice, ModelChoiceRefusal, ThreadEvent};
use serde_json::Value;
use uuid::Uuid;

use super::connection::{Connection, wait_for_reader};
use super::error::Error;
use super::protocol;

/// Error codes with which Claude Code answers `set_model` for an id it does
/// not know, as the Agent SDK documents them.
const UNKNOWN_VALUE: &[&str] = &["not_found", "catalog_unknown"];

enum Answer {
    Accepted,
    Refused(ModelChoiceRefusal),
}

impl Connection {
    /// Sends what changed since the last choice sent to this process and
    /// returns what to record. A refusal leaves the turn running on what
    /// Claude Code keeps; it is not sent again until the choice changes.
    pub(super) async fn apply_choice(
        &mut self,
        choice: &ModelChoice,
        turn: &Turn,
    ) -> Result<Vec<ThreadEvent>, Error> {
        let mut events = Vec::new();
        if choice.model != self.attempted.model {
            let model = choice.model.as_deref();
            let answer = self
                .choice_request(turn, |id| protocol::set_model(id, model))
                .await?;
            self.attempted.model.clone_from(&choice.model);
            match answer {
                Answer::Accepted => {
                    events.push(ThreadEvent::ReasoningLevelCleared);
                }
                Answer::Refused(reason) => events.push(refused(model, None, reason)),
            }
        }
        if choice.reasoning_level != self.attempted.reasoning_level
            || (choice.reasoning_level.is_some()
                && events.contains(&ThreadEvent::ReasoningLevelCleared))
        {
            let level = choice.reasoning_level.as_deref();
            let answer = self
                .choice_request(turn, |id| protocol::set_effort(id, level))
                .await?;
            self.attempted
                .reasoning_level
                .clone_from(&choice.reasoning_level);
            match (answer, level) {
                (Answer::Accepted, Some(level)) => {
                    events.push(ThreadEvent::ReasoningLevelReported {
                        level: level.to_owned(),
                    });
                }
                (Answer::Accepted, None) => events.push(ThreadEvent::ReasoningLevelCleared),
                (Answer::Refused(reason), _) => events.push(refused(None, level, reason)),
            }
        }
        Ok(events)
    }

    async fn choice_request(
        &self,
        turn: &Turn,
        request: impl FnOnce(&str) -> Value,
    ) -> Result<Answer, Error> {
        let _drop = self.late.allow_bounded_drop();
        let id = format!("{}{}", protocol::CHOICE_ID_PREFIX, Uuid::new_v4());
        let mut replies = self.replies();
        self.send(request(&id)).await?;
        let reply = wait_for_reader(
            self.activity(),
            Some(turn),
            "Claude Code to acknowledge its model settings",
            replies.wait_for(|reply| reply.as_ref().is_some_and(|reply| reply.id == id)),
        )
        .await;
        let Some(reply) = reply else {
            return Ok(Answer::Refused(ModelChoiceRefusal::NoAnswer));
        };
        let reply = reply.map_err(|_| self.reader_error())?;
        Ok(match reply.as_ref() {
            Some(reply) if reply.accepted => Answer::Accepted,
            Some(reply) => Answer::Refused(refusal(reply.error_code.as_deref())),
            None => Answer::Refused(ModelChoiceRefusal::NoAnswer),
        })
    }
}

fn refusal(code: Option<&str>) -> ModelChoiceRefusal {
    if code.is_some_and(|code| UNKNOWN_VALUE.contains(&code)) {
        ModelChoiceRefusal::UnknownValue
    } else {
        ModelChoiceRefusal::Refused
    }
}

fn refused(model: Option<&str>, level: Option<&str>, reason: ModelChoiceRefusal) -> ThreadEvent {
    ThreadEvent::ModelChoiceRefused {
        model: model.map(str::to_owned),
        reasoning_level: level.map(str::to_owned),
        reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_codes_name_the_refusal() {
        for (code, reason) in [
            (Some("not_found"), ModelChoiceRefusal::UnknownValue),
            (Some("catalog_unknown"), ModelChoiceRefusal::UnknownValue),
            (Some("restricted_by_org"), ModelChoiceRefusal::Refused),
            (Some("something_new"), ModelChoiceRefusal::Refused),
            (None, ModelChoiceRefusal::Refused),
        ] {
            assert_eq!(refusal(code), reason, "{code:?}");
        }
    }
}
