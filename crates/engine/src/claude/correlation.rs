//! Only associate untagged frames with a prompt after Claude takes it up.
//! Queueing leaves the prompt waiting for a start marker or attributed output.

use serde_json::Value;

use super::translate::string;

#[derive(Debug)]
pub(super) struct Correlation {
    pub id: String,
    state: State,
    queued: bool,
    competing: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum State {
    AwaitingStart,
    Open,
    Suspended,
    Ended,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Ownership {
    Owned,
    Unowned,
    Marker,
    Started,
    DidNotStart,
    Queued,
    Candidate,
    Confirmed,
    Uncertain,
}

impl Correlation {
    pub(super) fn new(id: String) -> Self {
        Self {
            id,
            state: State::AwaitingStart,
            queued: false,
            competing: false,
        }
    }

    pub(super) fn owns_untagged(&self) -> bool {
        self.state == State::Open
    }

    pub(super) fn ended(&self) -> bool {
        self.state == State::Ended
    }

    pub(super) fn untagged(&self) -> Ownership {
        if self.owns_untagged() {
            Ownership::Owned
        } else {
            Ownership::Unowned
        }
    }

    pub(super) fn frame(&mut self, frame: &Value) -> Ownership {
        let root = frame["parent_tool_use_id"].is_null();
        match string(frame, "type") {
            Some("command_lifecycle") if root => return self.lifecycle(frame),
            Some("user") if root && frame["isReplay"] == true => {
                if string(frame, "uuid") == Some(self.id.as_str()) && self.state != State::Ended {
                    self.state = State::Open;
                    return Ownership::Started;
                }
                return Ownership::Marker;
            }
            Some("control_request" | "control_cancel_request") => {
                return self.attributed(frame);
            }
            Some("result") if root => {
                let ownership = self.attributed(frame);
                if ownership == Ownership::Owned {
                    let result_only =
                        matches!(self.state, State::AwaitingStart | State::Open) && !self.competing;
                    self.state = State::Ended;
                    return if result_only {
                        Ownership::Confirmed
                    } else {
                        Ownership::Owned
                    };
                }
                if self.state == State::AwaitingStart
                    && !self.queued
                    && !self.competing
                    && !tagged(frame)
                {
                    self.state = State::Ended;
                    return Ownership::Uncertain;
                }
                self.competing = false;
                return Ownership::Unowned;
            }
            Some(
                "assistant" | "stream_event" | "user" | "tool_progress" | "rate_limit_event"
                | "conversation_reset",
            ) => {
                return self.content(frame);
            }
            Some("system")
                if matches!(
                    string(frame, "subtype"),
                    Some(
                        "api_retry"
                            | "compact_boundary"
                            | "model_refusal_fallback"
                            | "permission_denied"
                    )
                ) || frame["status"] == "compacting"
                    || !frame["compact_result"].is_null() =>
            {
                return self.content(frame);
            }
            _ => {}
        }
        self.untagged()
    }

    fn content(&mut self, frame: &Value) -> Ownership {
        let ownership = self.attributed(frame);
        if self.state != State::AwaitingStart {
            return ownership;
        }
        if tagged(frame) {
            if ownership == Ownership::Unowned {
                self.competing = true;
            } else if !self.competing
                && frame["parent_tool_use_id"].is_null()
                && frame["agent_id"].is_null()
            {
                self.state = State::Open;
                return Ownership::Confirmed;
            }
            return ownership;
        }
        if self.competing || self.queued {
            Ownership::Unowned
        } else {
            Ownership::Candidate
        }
    }

    fn lifecycle(&mut self, frame: &Value) -> Ownership {
        let matches = string(frame, "command_uuid") == Some(self.id.as_str());
        match string(frame, "state") {
            Some("started") if matches && self.state != State::Ended => {
                self.state = State::Open;
                return Ownership::Started;
            }
            Some("queued") if matches && self.state == State::AwaitingStart => {
                self.queued = true;
                return Ownership::Queued;
            }
            Some("started") if self.owns_untagged() => self.state = State::Suspended,
            Some("started") if self.state == State::AwaitingStart => self.competing = true,
            Some("completed") if matches && self.state == State::AwaitingStart => {
                self.state = State::Ended;
                return Ownership::Uncertain;
            }
            Some("cancelled" | "canceled" | "failed")
                if matches && self.state == State::AwaitingStart =>
            {
                self.state = State::Ended;
                return Ownership::DidNotStart;
            }
            _ => {}
        }
        Ownership::Marker
    }

    pub(super) fn explicitly_owns(&self, frame: &Value) -> bool {
        (frame["user_message_uuid"] == self.id
            || frame["user_message_uuids"]
                .as_array()
                .is_some_and(|ids| ids.iter().any(|id| id == &self.id)))
            && self.attributed(frame) == Ownership::Owned
    }

    fn attributed(&self, frame: &Value) -> Ownership {
        let tags = &frame["user_message_uuids"];
        if !(tags.is_null() || tags.is_array()) {
            return Ownership::Unowned;
        }
        let mut ids = tags
            .as_array()
            .into_iter()
            .flatten()
            .chain(frame.get("user_message_uuid").filter(|id| !id.is_null()));
        let owns_prompt = ids.next().map_or_else(
            || self.owns_untagged(),
            |first| first == &self.id && ids.all(|id| id == &self.id),
        );
        let foreign_origin = foreign_origin(frame);
        if self.state == State::Ended || foreign_origin || !owns_prompt {
            return Ownership::Unowned;
        }
        Ownership::Owned
    }
}

fn tagged(frame: &Value) -> bool {
    foreign_origin(frame)
        || !frame["user_message_uuid"].is_null()
        || !frame["user_message_uuids"].is_null()
}

fn foreign_origin(frame: &Value) -> bool {
    !frame["origin"].is_null() && frame["origin"]["kind"] != "human"
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn foreign_tagged_results_cannot_end_an_open_prompt() {
        let mut prompt = Correlation::new("mine".into());
        assert_eq!(
            prompt.frame(&json!({
                "type": "command_lifecycle", "command_uuid": "mine", "state": "started",
            })),
            Ownership::Started
        );
        assert_eq!(
            prompt.frame(&json!({
                "type": "result", "user_message_uuids": ["other"],
            })),
            Ownership::Unowned
        );
        assert_eq!(
            prompt.frame(&json!({
                "type": "result", "user_message_uuid": "mine", "user_message_uuids": ["mine", "other"],
            })),
            Ownership::Unowned
        );
        assert_eq!(
            prompt.frame(&json!({
                "type": "result", "user_message_uuids": ["mine"],
            })),
            Ownership::Confirmed
        );
        assert_eq!(
            prompt.frame(&json!({
                "type": "result", "user_message_uuids": ["mine"],
            })),
            Ownership::Unowned
        );
    }

    #[test]
    fn a_result_can_supply_its_own_correlation_without_releasing_ambiguous_text() {
        let mut prompt = Correlation::new("mine".into());
        assert_eq!(
            prompt.frame(&json!({
                "type": "command_lifecycle", "command_uuid": "mine", "state": "queued",
            })),
            Ownership::Queued
        );
        assert_eq!(
            prompt.frame(&json!({ "type": "assistant" })),
            Ownership::Unowned
        );
        assert_eq!(
            prompt.frame(&json!({ "type": "result" })),
            Ownership::Unowned
        );
        assert_eq!(
            prompt.frame(&json!({
                "type": "result", "user_message_uuid": "mine",
            })),
            Ownership::Confirmed
        );
    }
}
