//! Proof that Codex recorded the exact input submitted by avcode.

use serde_json::Value;

use super::{Message, identity};

pub(super) fn recorded(message: &Message, thread: &str, turn: &str, client: &str) -> bool {
    let Message::Notification { method, params } = message else {
        return false;
    };
    if identity(params, "threadId") != Some(thread) {
        return false;
    }
    match method.as_str() {
        "item/started" | "item/completed" => {
            identity(params, "turnId") == Some(turn) && user_message(&params["item"], client)
        }
        "turn/started" | "turn/completed" => snapshot(&params["turn"], turn, client),
        _ => false,
    }
}

pub(super) fn snapshot(value: &Value, turn: &str, client: &str) -> bool {
    identity(value, "id") == Some(turn)
        && value["items"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| user_message(item, client)))
}

fn user_message(item: &Value, client: &str) -> bool {
    item["type"] == "userMessage"
        && identity(item, "id").is_some()
        && identity(item, "clientId") == Some(client)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_receipt_requires_the_owned_turn_and_exact_client_message_id() {
        for (thread, turn, client, matched) in [
            ("root", "turn", "wake", true),
            ("other", "turn", "wake", false),
            ("root", "prior", "wake", false),
            ("root", "turn", "person", false),
        ] {
            let message = Message::Notification {
                method: "item/started".into(),
                params: json!({"threadId":thread,"turnId":turn,"item":{"type":"userMessage","id":"u","clientId":client}}),
            };
            assert_eq!(recorded(&message, "root", "turn", "wake"), matched);
        }
    }
}
