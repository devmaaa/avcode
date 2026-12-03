//! Status and cancel use the owning thread's delivery record.

use avcode_events::{
    DelegationId, DelegationOutcome, DelegationRequest, DelegationResult, DelegationState,
    DelegationStatus, Seq, ThreadInfo, TurnId,
};
use avcode_storage::{
    DelegationAssignment, DelegationCohort, DelegationLedger, DelegationReceipt, DelegationWrite,
    Store, ThreadRecord,
};

use super::*;

#[tokio::test]
async fn settled_results_show_automatic_delivery_pending() {
    let mut running = lifecycle::Running::start(PermissionMode::Ask, completed_child()).await;
    running
        .bridge
        .send(client::launch(2, "Review", false))
        .await;
    running
        .replay
        .permission(PermissionOptionKind::AllowOnce, Some("avcode:delegate"))
        .await;
    let launch = client::payload(&running.bridge.result(2).await);
    let id = launch["delegation_id"].as_str().unwrap();
    loop {
        if let EngineEvent::Thread { thread, entry } = running.replay.next().await
            && thread == running.replay.root
            && matches!(entry.event, ThreadEvent::DelegationChanged {
                delegation, state: DelegationState::Settled { .. },
            } if delegation.0 == id)
        {
            break;
        }
    }
    assert_answers(
        &mut running.bridge,
        id,
        &json!({"outcome":"completed","delivery":"pending"}),
    )
    .await;
}

#[tokio::test]
async fn settled_results_held_after_restart_explain_manual_delivery() {
    assert_saved_answers(
        false,
        &json!({
            "outcome":"completed",
            "delivery":"held",
            "message":"Ask the person to press \"Deliver results now\" after this turn."
        }),
    )
    .await;
}

#[tokio::test]
async fn settled_results_already_delivered_show_only_the_outcome() {
    assert_saved_answers(true, &json!({"outcome":"completed"})).await;
}

async fn assert_answers(bridge: &mut client::Direct, id: &str, expected: &Value) {
    for (rpc, tool) in [(3, "status"), (4, "cancel")] {
        let result = bridge.call(rpc, tool, json!({"delegation_id":id})).await;
        assert_eq!(result["isError"], false, "{tool}: {result}");
        assert_eq!(client::payload(&result), *expected, "{tool}");
    }
}

async fn assert_saved_answers(reported: bool, expected: &Value) {
    let directory = scratch();
    let path = directory.path().canonicalize().unwrap();
    let executable = prepare_home(&path);
    let gate = path.join("finish");
    let lock = fs::File::create(&gate).unwrap();
    lock.lock().unwrap();
    let plan = plans::plan(
        &path,
        &DriverSpec::Antigravity,
        vec![
            json!({"mcp_proxy":"ctl"}),
            plans::stdout(&json!({"jsonrpc":"2.0","method":"session/update","params":{
                "sessionId":"acp-thread","update":{"sessionUpdate":"agent_message_chunk",
                    "content":{"type":"text","text":"Bridge ready."}}
            }})),
            json!({"lock":gate}),
        ],
        false,
    );
    fs::write(path.join("replay.json"), plan.to_string()).unwrap();
    let root = seed_settled_root(&path, reported);
    let (mut engine, mut events) = start(config(&path, &executable)).unwrap();
    engine
        .send(Command::SendPrompt {
            thread: root.clone(),
            text: plans::PROMPT.into(),
            request: None,
        })
        .unwrap();
    loop {
        if let EngineEvent::Thread { thread, entry } = next(&mut events).await
            && thread == root
            && matches!(entry.event, ThreadEvent::MessageChunk { text } if text == "Bridge ready.")
        {
            break;
        }
    }
    let mut bridge = client::Direct::connect(&path.join("ctl")).await;
    assert_answers(&mut bridge, "review", expected).await;
    bridge.close().await;
    drop(lock);
    engine.shutdown();
}

fn seed_settled_root(path: &Path, reported: bool) -> ThreadId {
    let mut store = Store::open(path.join("threads.sqlite")).unwrap();
    let root = ThreadId::new("saved-root");
    store
        .create_thread(&ThreadRecord {
            info: ThreadInfo {
                id: root.clone(),
                parent: None,
                driver: DriverSpec::Antigravity,
            },
            harness_session_id: None,
            title: "Saved review".into(),
            model: None,
            working_directory: Some(path.to_str().unwrap().into()),
            permission_mode: PermissionMode::Ask,
            created_at_ms: 1,
            updated_at_ms: 1,
            projection: Default::default(),
        })
        .unwrap();
    let id = DelegationId("review".into());
    let turn = TurnId(Seq::FIRST);
    let item = DelegationAssignment {
        request: DelegationRequest {
            id: id.clone(),
            turn,
            cohort: turn,
            ..Default::default()
        },
        status: DelegationStatus {
            id,
            state: DelegationState::Settled {
                result: DelegationResult {
                    outcome: DelegationOutcome::Completed,
                    excerpt: CHILD_TEXT.into(),
                    ..Default::default()
                },
            },
            ..Default::default()
        },
        reported,
        ..Default::default()
    };
    store
        .write_delegation(
            &root,
            &[],
            &DelegationWrite {
                ledger: DelegationLedger {
                    requests: vec![DelegationReceipt {
                        turn,
                        assignment: Some(item),
                        ..Default::default()
                    }],
                    cohorts: vec![DelegationCohort {
                        turn,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                overview: avcode_events::DelegationOverview {
                    unfinished: 0,
                    results_waiting: usize::from(!reported),
                    resend_may_repeat: false,
                },
                child: None,
            },
        )
        .unwrap();
    root
}
