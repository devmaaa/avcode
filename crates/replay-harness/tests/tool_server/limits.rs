use super::*;
use avcode_engine::ScriptDelegation;
use avcode_events::{DelegationOutcome, DelegationState};

use super::lifecycle::Running;

fn held() -> Script {
    Script::new().delegation(ScriptDelegation::Hold)
}

fn args(title: &str, harness: Harness) -> Value {
    json!({"title":title,"assignment":"Review the change.","harness":harness,"model":"review"})
}

async fn start_assignment(
    running: &mut Running,
    rpc: u64,
    title: &str,
    harness: Harness,
) -> String {
    running
        .bridge
        .send(client::tool(rpc, "delegate", args(title, harness), false))
        .await;
    running
        .replay
        .permission(PermissionOptionKind::AllowOnce, Some("avcode:delegate"))
        .await;
    let result = running.bridge.result(rpc).await;
    assert_eq!(result["isError"], false, "{result}");
    result["structuredContent"]["delegation"]["id"]
        .as_str()
        .unwrap()
        .into()
}

async fn at_limit(running: &mut Running, rpc: u64, harness: Harness, reason: &str) {
    running
        .bridge
        .send(client::tool(
            rpc,
            "delegate",
            args("Over the limit", harness),
            true,
        ))
        .await;
    let result = running.bridge.result(rpc).await;
    assert_eq!(result["isError"], true);
    assert_eq!(result["structuredContent"]["code"], "limit_reached");
    assert_eq!(result["structuredContent"]["refusal"], reason);
}

async fn settle(replay: &mut Replay, delegation: &str, outcome: DelegationOutcome) {
    loop {
        if let EngineEvent::Thread { thread, entry } = replay.next().await
            && thread == replay.root
            && let ThreadEvent::DelegationChanged {
                delegation: id,
                state: DelegationState::Settled { result },
            } = entry.event
            && id.0 == delegation
        {
            assert_eq!(result.outcome, outcome);
            break;
        }
    }
}

#[tokio::test]
async fn bridge_enforces_the_harness_limit_and_cancels_a_child() {
    let mut running = Running::start(PermissionMode::Ask, held()).await;
    let first = start_assignment(&mut running, 2, "First", Harness::Codex).await;
    start_assignment(&mut running, 3, "Second", Harness::Codex).await;
    at_limit(&mut running, 4, Harness::Codex, "per_harness").await;
    let result = running
        .bridge
        .call(5, "cancel", json!({"delegation_id":first}))
        .await;
    assert_eq!(result["structuredContent"]["type"], "cancelled");
    settle(&mut running.replay, &first, DelegationOutcome::Cancelled).await;
    let status = running
        .bridge
        .call(6, "status", json!({"delegation_id":first}))
        .await;
    assert_eq!(
        status["structuredContent"]["delegation"]["state"]["result"]["outcome"],
        "cancelled"
    );
}

#[tokio::test]
async fn bridge_enforces_the_root_limit() {
    let harnesses = [Harness::Codex, Harness::ClaudeCode, Harness::Antigravity];
    let mut running = Running::with_targets(
        PermissionMode::Ask,
        harnesses.map(|harness| (harness, held())),
    )
    .await;
    for (index, harness) in harnesses.into_iter().enumerate() {
        start_assignment(&mut running, index as u64 + 2, "Each harness", harness).await;
    }
    at_limit(&mut running, 5, Harness::Codex, "per_root").await;
}

#[tokio::test]
async fn bridge_enforces_the_app_wide_limit_across_roots() {
    let mut running = Running::with_targets(
        PermissionMode::Ask,
        [Harness::Codex, Harness::ClaudeCode, Harness::Antigravity]
            .map(|harness| (harness, held())),
    )
    .await;
    start_assignment(&mut running, 2, "First", Harness::Codex).await;
    start_assignment(&mut running, 3, "Second", Harness::Codex).await;
    let second = running.add_root().await;
    let _first_root_bridge = std::mem::replace(&mut running.bridge, second);
    start_assignment(&mut running, 2, "Third", Harness::ClaudeCode).await;
    start_assignment(&mut running, 3, "Fourth", Harness::ClaudeCode).await;
    at_limit(&mut running, 4, Harness::Antigravity, "app_wide").await;
}

#[tokio::test]
async fn bridge_enforces_the_cohort_limit_after_children_finish() {
    let mut running = Running::start(PermissionMode::Ask, completed_child()).await;
    for index in 0..6 {
        let id = start_assignment(
            &mut running,
            index + 2,
            &format!("Review {index}"),
            Harness::Codex,
        )
        .await;
        settle(&mut running.replay, &id, DelegationOutcome::Completed).await;
    }
    at_limit(&mut running, 8, Harness::Codex, "per_cohort").await;
}
