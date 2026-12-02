//! Reconciles unknown wake delivery against a bounded page of saved Codex items.

use std::time::Duration;

use avcode_events::WakeId;
use serde_json::{Value, json};

use crate::driver::Turn;

use super::connection::{Connection, Frames};
use super::{exchange, protocol::identity};

const PAGE_ITEMS: usize = 64;

pub(super) async fn reconcile(
    connection: &mut Connection,
    frames: &mut Frames,
    turn: &Turn,
    thread: &str,
) {
    let candidates = turn.wake_receipt_candidates().await;
    if candidates.is_empty() {
        return;
    }
    let request = exchange::request(
        connection,
        frames,
        turn,
        "thread/items/list",
        json!({
            "threadId":thread, "limit":PAGE_ITEMS, "sortDirection":"desc",
        }),
    );
    if let Ok(Ok(page)) = tokio::time::timeout(Duration::from_millis(300), request).await {
        turn.report_wake_receipts(confirmed(&page, candidates));
    }
}

fn confirmed(page: &Value, mut candidates: Vec<WakeId>) -> Vec<WakeId> {
    candidates.retain(|wake| {
        page["data"]
            .as_array()
            .into_iter()
            .flatten()
            .take(PAGE_ITEMS)
            .any(|entry| {
                let item = &entry["item"];
                identity(entry, "turnId").is_some()
                    && item["type"] == "userMessage"
                    && identity(item, "id").is_some()
                    && identity(item, "clientId") == Some(wake.0.as_str())
            })
    });
    candidates
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_user_message_can_confirm_only_its_own_wake() {
        let page = json!({"data":[
            {"turnId":"t", "item":{"id":"i","type":"userMessage","clientId":"received"}},
            {"turnId":"t", "item":{"id":"a","type":"agentMessage","clientId":"foreign"}},
            {"item":{"id":"u","type":"userMessage","clientId":"unscoped"}}
        ]});
        let candidates = ["received", "foreign", "unscoped", "absent"]
            .map(|id| WakeId(id.into()))
            .to_vec();
        assert_eq!(confirmed(&page, candidates), [WakeId("received".into())]);
    }
}
