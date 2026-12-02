//! Only associate untagged frames with a prompt after Claude takes it up.
//! Queueing is an acknowledgement of receipt, before any preceding wake ends.

use serde_json::Value;

use super::translate::string;

#[derive(Debug)]
pub(super) struct Correlation {
    pub id: String,
    state: State,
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
}

impl Correlation {
    pub(super) fn new(id: String) -> Self {
        Self {
            id,
            state: State::AwaitingStart,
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
            Some("result") if root => {
                let ownership = self.attributed(frame);
                if ownership == Ownership::Owned {
                    self.state = State::Ended;
                }
                return ownership;
            }
            Some("assistant" | "stream_event" | "user" | "tool_progress" | "rate_limit_event") => {
                return self.attributed(frame);
            }
            Some("system")
                if matches!(
                    string(frame, "subtype"),
                    Some("api_retry" | "compact_boundary" | "model_refusal_fallback")
                ) || frame["status"] == "compacting" =>
            {
                return self.attributed(frame);
            }
            _ => {}
        }
        self.untagged()
    }

    fn lifecycle(&mut self, frame: &Value) -> Ownership {
        let matches = string(frame, "command_uuid") == Some(self.id.as_str());
        match string(frame, "state") {
            Some("started") if matches && self.state != State::Ended => {
                self.state = State::Open;
                return Ownership::Started;
            }
            Some("started") if self.owns_untagged() => self.state = State::Suspended,
            Some("completed" | "cancelled" | "canceled" | "failed")
                if matches && self.state == State::AwaitingStart =>
            {
                self.state = State::Ended;
                return Ownership::DidNotStart;
            }
            _ => {}
        }
        Ownership::Marker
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
        let foreign_origin = string(&frame["origin"], "kind").is_some_and(|kind| kind != "human");
        if self.state == State::Ended || foreign_origin || !owns_prompt {
            return Ownership::Unowned;
        }
        Ownership::Owned
    }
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
            Ownership::Owned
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
            Ownership::Marker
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
            Ownership::Owned
        );
    }
}
