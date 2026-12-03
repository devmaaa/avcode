use std::fs::File;

use super::*;

pub(super) struct Running {
    pub(super) replay: Replay,
    gate: File,
    _directory: tempfile::TempDir,
    pub(super) bridge: client::Direct,
}

impl Running {
    pub(super) async fn start(mode: PermissionMode, child: Script) -> Self {
        Self::with_targets(mode, [(Harness::Codex, child)]).await
    }

    pub(super) async fn with_targets(
        mode: PermissionMode,
        targets: impl IntoIterator<Item = (Harness, Script)>,
    ) -> Self {
        let directory = scratch();
        let path = directory.path().join("allow-parent-to-end");
        let gate = File::create(&path).unwrap();
        gate.lock().unwrap();
        let steps = [
            save_ticket(),
            json!({"mcp_proxy":"ctl"}),
            json!({"stdout":concat!(
                r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"acp-thread","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Bridge ready."}}}}"#, "\n"
            )}),
            json!({"lock":path}),
        ];
        let mut replay =
            Replay::with_targets(DriverSpec::Antigravity, mode, steps.into(), true, targets).await;
        wait_ready(&mut replay).await;
        let bridge = client::Direct::connect(&replay.directory.path().join("ctl")).await;
        Self {
            replay,
            gate,
            _directory: directory,
            bridge,
        }
    }

    pub(super) async fn add_root(&mut self) -> client::Direct {
        let path = self.replay.directory.path();
        let working = path.join("r");
        fs::create_dir(&working).unwrap();
        fs::copy(path.join("replay.json"), working.join("replay.json")).unwrap();
        self.replay
            .engine
            .send(Command::StartThread {
                choice: Default::default(),
                request: RequestId(2),
                driver: DriverSpec::Antigravity,
                parent: None,
                working_directory: Some(working.to_str().unwrap().into()),
                initial_prompt: Some(plans::PROMPT.into()),
                permission_mode: PermissionMode::Ask,
            })
            .unwrap();
        loop {
            if let EngineEvent::ThreadStarted {
                request: Some(RequestId(2)),
                thread,
            } = self.replay.next().await
            {
                self.replay.root = thread.id;
                break;
            }
        }
        wait_ready(&mut self.replay).await;
        client::Direct::connect(&working.join("ctl")).await
    }

    async fn pending(&mut self, id: u64, title: &str) -> PermissionId {
        self.bridge.send(client::launch(id, title, false)).await;
        self.replay.wait_permission(Some("avcode:delegate")).await.0
    }

    async fn withdrawn(&mut self, permission: &PermissionId) {
        loop {
            if let EngineEvent::Thread { thread, entry } = self.replay.next().await
                && thread == self.replay.root
            {
                match entry.event {
                    ThreadEvent::PermissionResolved { id, outcome, .. } if &id == permission => {
                        assert_eq!(outcome, PermissionOutcome::Cancelled);
                        return;
                    }
                    ThreadEvent::DelegatedThreadLinked(_) => {
                        panic!("a cancelled call started a child")
                    }
                    _ => {}
                }
            }
        }
    }
}

async fn wait_ready(replay: &mut Replay) {
    loop {
        if let EngineEvent::Thread { thread, entry } = replay.next().await
            && thread == replay.root
            && matches!(entry.event, ThreadEvent::MessageChunk { text } if text == "Bridge ready.")
        {
            break;
        }
    }
}

#[tokio::test]
async fn denied_permission_and_read_only_return_typed_refusals() {
    let mut ask = Running::start(PermissionMode::Ask, completed_child()).await;
    let mut denied = client::launch(2, "Deny", true);
    denied["params"]["arguments"]["request_id"] = json!("denied-id");
    denied["params"]["arguments"]["assignment"] = json!("Check wide");
    ask.bridge.send(denied).await;
    assert_eq!(
        ask.bridge.recv().await["params"]["progressToken"],
        "approval-2"
    );
    ask.replay
        .permission(PermissionOptionKind::RejectOnce, Some("avcode:delegate"))
        .await;
    assert_refusal(&ask.bridge.result(2).await, "person_refused", None);
    let mut retry = client::launch(3, "Different title", true);
    retry["params"]["arguments"]["request_id"] = json!("another-id");
    retry["params"]["arguments"]["permission_mode"] = json!("read_only");
    retry["params"]["arguments"]["assignment"] = json!("  CHECK   wide. ");
    ask.bridge.send(retry).await;
    assert_refusal(&ask.bridge.result(3).await, "person_refused", None);
    let mut retry = client::launch(4, "Deny", false);
    retry["params"]["arguments"]["request_id"] = json!("denied-id");
    retry["params"]["arguments"]["assignment"] = json!("  CHECK   wide. ");
    ask.bridge.send(retry).await;
    assert_refusal(&ask.bridge.result(4).await, "person_refused", None);
    ask.bridge.close().await;
    drop(ask.gate);
    ask.replay.finished_root().await;
    assert_eq!(
        ask.replay
            .observed
            .iter()
            .filter(|event| matches!(event, EngineEvent::Thread { entry, .. }
                if matches!(entry.event, ThreadEvent::PermissionRequest { .. })))
            .count(),
        1
    );

    let directory = scratch();
    let path = directory.path().join("finish-read-only-turn");
    let gate = File::create(&path).unwrap();
    gate.lock().unwrap();
    // Codex can verify a Read only sandbox. Antigravity rejects that mode.
    let mut read = Replay::with_targets(
        DriverSpec::Codex,
        PermissionMode::ReadOnly,
        vec![
            json!({"mcp_proxy":"ctl"}),
            plans::stdout(&json!({"method":"item/agentMessage/delta","params":{
                "threadId":"codex-thread","turnId":"turn-1","itemId":"ready","delta":"Bridge ready."
            }})),
            json!({"lock":path}),
        ],
        false,
        [(Harness::Codex, completed_child())],
    )
    .await;
    wait_ready(&mut read).await;
    let mut bridge = client::Direct::connect(&read.directory.path().join("ctl")).await;
    bridge.send(client::launch(2, "Read only", true)).await;
    assert_refusal(
        &bridge.result(2).await,
        "permission_ceiling",
        Some("read_only"),
    );
    bridge.close().await;
    drop(gate);
    read.finished_root().await;
    assert!(
        !read
            .observed
            .iter()
            .any(|event| matches!(event, EngineEvent::Thread { entry, .. }
        if matches!(entry.event, ThreadEvent::DelegatedThreadLinked(_))))
    );
}

#[tokio::test]
async fn cancelling_an_rpc_and_losing_a_connection_withdraw_waiting_permissions() {
    let mut running = Running::start(PermissionMode::Ask, completed_child()).await;
    let first = running.pending(2, "Cancel via notification").await;
    running
        .bridge
        .send(json!({
            "jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":2}
        }))
        .await;
    running.withdrawn(&first).await;
    let second = running.pending(3, "Cancel via disconnect").await;
    let bridge = std::mem::replace(&mut running.bridge, client::Direct::open(None).await);
    bridge.close().await;
    running.withdrawn(&second).await;
}

#[tokio::test]
async fn turn_end_withdraws_approval_and_idle_tool_calls_are_refused() {
    let mut running = Running::start(PermissionMode::Ask, completed_child()).await;
    let waiting = running.pending(2, "End the turn").await;
    running.gate.unlock().unwrap();
    running.withdrawn(&waiting).await;
    assert_eq!(
        client::payload(&running.bridge.result(2).await)["code"],
        "no_active_turn"
    );
    let result = running.bridge.call(3, "capabilities", json!({})).await;
    assert_eq!(client::payload(&result)["code"], "no_active_turn");
}

#[tokio::test]
async fn loss_of_the_engine_resolves_a_forwarded_call_and_then_reports_unavailability() {
    use avcode_mcp_bridge::{CAPABILITY_BYTES, wire};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;

    // Simulate endpoint loss while the bridge remains alive. Orderly engine
    // shutdown stops the entire replay harness process group.
    let directory = scratch();
    let socket = directory.path().join("mcp.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    let ticket = directory.path().join("registration-test");
    let capability = [7; CAPABILITY_BYTES];
    fs::write(&ticket, capability).unwrap();
    fs::set_permissions(&ticket, fs::Permissions::from_mode(0o600)).unwrap();
    let endpoint = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        stream.write_u8(wire::HANDSHAKE_READY).await.unwrap();
        let mut bytes = [0; CAPABILITY_BYTES];
        stream.read_exact(&mut bytes).await.unwrap();
        assert_eq!(bytes, capability);
        stream.write_u8(wire::HANDSHAKE_OK).await.unwrap();
        let mut stream = BufReader::new(stream);
        let mut line = String::new();
        stream.read_line(&mut line).await.unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&line).unwrap(),
            client::initialize()
        );
        wire::write(
            stream.get_mut(),
            &wire::response(json!(1), wire::initialize("2025-11-25")),
        )
        .await
        .unwrap();
        for expected in ["notifications/initialized", "tools/call"] {
            line.clear();
            stream.read_line(&mut line).await.unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(&line).unwrap()["method"],
                expected
            );
        }
    });
    let mut bridge = client::Direct::open(Some(&ticket)).await;
    bridge
        .send(client::tool(
            2,
            "cancel",
            json!({"delegation_id":"child"}),
            false,
        ))
        .await;
    let error = bridge.result(2).await;
    assert_unconfirmed(&error);
    let offline = bridge.call(3, "capabilities", json!({})).await;
    assert_eq!(client::payload(&offline)["code"], "engine_unavailable");
    bridge.close().await;
    endpoint.await.unwrap();
}

#[tokio::test]
async fn absent_socket_still_negotiates_and_answers_in_stdio() {
    let mut bridge = client::Direct::open(None).await;
    bridge
        .send(client::request(2, "tools/list", json!({})))
        .await;
    assert_eq!(bridge.result(2).await, json!({"tools":[]}));
    assert_eq!(
        client::payload(&bridge.call(3, "capabilities", json!({})).await)["code"],
        "engine_unavailable"
    );
    let cancel = bridge
        .call(4, "cancel", json!({"delegation_id":"child"}))
        .await;
    assert_unconfirmed(&cancel);
    bridge.close().await;
}

fn assert_unconfirmed(result: &Value) {
    assert_eq!(result["isError"], true);
    assert_eq!(
        client::payload(result),
        json!({
            "code":"engine_unavailable",
            "message":"Tell the person the stop is unconfirmed because avcode is unavailable."
        })
    );
}

#[tokio::test]
async fn handshake_overload_has_one_protocol_error_and_keeps_the_live_bridge() {
    use tokio::io::AsyncReadExt;
    use tokio::net::UnixStream;

    let mut running = Running::start(PermissionMode::Ask, completed_child()).await;
    let ticket = running.replay.registration();
    let socket = ticket.with_file_name("mcp.sock");
    let mut held = Vec::new();
    for _ in 0..8 {
        let mut stream = UnixStream::connect(&socket).await.unwrap();
        assert_eq!(
            stream.read_u8().await.unwrap(),
            avcode_mcp_bridge::wire::HANDSHAKE_READY
        );
        held.push(stream);
    }
    let mut busy = client::Direct::spawn(Some(&ticket));
    busy.send(client::initialize()).await;
    assert_eq!(
        busy.recv().await,
        json!({
            "jsonrpc":"2.0","id":1,"error":{"code":-32000,"message":"avcode's local tool server has too many connections."}
        })
    );
    busy.expect_eof().await;
    busy.close().await;
    assert_eq!(
        running.bridge.call(2, "capabilities", json!({})).await["isError"],
        false
    );
    drop(held);
}

#[tokio::test]
async fn a_retry_while_waiting_reuses_the_launch_and_explicit_conflicts_are_refused() {
    let mut running = Running::start(PermissionMode::Ask, completed_child()).await;
    running
        .bridge
        .send(client::request(6, "tools/list", json!({})))
        .await;
    let list = running.bridge.result(6).await;
    let description = list["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "avcode_delegate")
        .unwrap()["description"]
        .as_str()
        .unwrap();
    assert!(description.contains("Retry delivery in the same turn with identical arguments."));
    let mut first = client::launch(2, "Retry", false);
    first["params"]["arguments"]["request_id"] = json!("same-request");
    let mut retry = first.clone();
    retry["id"] = json!(3);
    running.bridge.send(first).await;
    running.bridge.send(retry.clone()).await;
    // The capabilities reply is an ordering barrier through the engine task.
    assert_eq!(
        running.bridge.call(4, "capabilities", json!({})).await["isError"],
        false
    );
    running
        .replay
        .permission(PermissionOptionKind::AllowOnce, Some("avcode:delegate"))
        .await;
    let first = running.bridge.result(2).await;
    let second = running.bridge.result(3).await;
    assert_eq!(first, second);
    assert!(client::payload(&first)["delegation_id"].is_string());
    retry["id"] = json!(5);
    retry["params"]["arguments"]["title"] = json!("Different");
    running.bridge.send(retry).await;
    assert_eq!(
        client::payload(&running.bridge.result(5).await)["code"],
        "request_conflict"
    );
}

#[tokio::test]
async fn a_child_harness_has_no_registration_and_cannot_present_its_parents_capability() {
    let gate_dir = scratch();
    let gate_path = gate_dir.path().join("open");
    let gate = File::create(&gate_path).unwrap();
    gate.lock().unwrap();
    let mut parent = Replay::start(
        DriverSpec::Antigravity,
        PermissionMode::Ask,
        vec![save_ticket(), ready(), json!({"lock":gate_path})],
        false,
        completed_child(),
    )
    .await;
    wait_ready(&mut parent).await;
    let path = parent.directory.path().canonicalize().unwrap();
    let working = path.join("r");
    fs::create_dir(&working).unwrap();
    let ticket = parent.registration();
    let attempt = (0..2)
        .flat_map(|_| {
            [
                json!({"mcp_start_path":ticket}),
                client::send(client::initialize()),
                client::receive(json!({"id":1,"result":{"serverInfo":{"name":"avcode"}}})),
                client::send(client::initialized()),
                client::send(client::request(2, "tools/list", json!({}))),
                client::receive(json!({"id":2,"result":{"tools":[]}})),
                json!("mcp_close"),
            ]
        })
        .collect();
    let mut plain = plans::plan(&path, &DriverSpec::Antigravity, attempt, false);
    let steps = plain["steps"].as_array_mut().unwrap();
    steps.retain(|step| step.get("mcp_start").is_none());
    let setup = steps
        .iter_mut()
        .find(|step| step["expect_subset"]["method"] == "session/new")
        .unwrap();
    setup["expect_subset"]["params"]["mcpServers"] = json!([]);
    fs::write(working.join("replay.json"), plain.to_string()).unwrap();
    parent
        .engine
        .send(Command::StartThread {
            choice: Default::default(),
            request: RequestId(2),
            driver: DriverSpec::Antigravity,
            parent: Some(parent.root.clone()),
            working_directory: Some(working.to_str().unwrap().into()),
            initial_prompt: Some(plans::PROMPT.into()),
            permission_mode: PermissionMode::Ask,
        })
        .unwrap();
    loop {
        if let EngineEvent::Thread { thread, entry } = parent.next().await
            && thread != parent.root
            && let ThreadEvent::TurnEnd { reason, detail, .. } = entry.event
        {
            let failure = fs::read_to_string(working.join("mcp-replay-error")).ok();
            assert_eq!(
                reason,
                avcode_events::StopReason::Completed,
                "{detail:?} {failure:?}"
            );
            break;
        }
    }
    assert!(ticket.exists());
    gate.unlock().unwrap();
    parent.finished_root().await;
    assert_eq!(
        parent
            .observed
            .iter()
            .filter(|event| matches!(event,
                EngineEvent::Thread { thread, entry } if thread == &parent.root
                && matches!(entry.event, ThreadEvent::ToolServerUnavailable)
            ))
            .count(),
        1
    );
    parent.engine.shutdown();
    assert!(!ticket.exists());
}

fn ready() -> Value {
    plans::stdout(&json!({"jsonrpc":"2.0","method":"session/update","params":{
        "sessionId":"acp-thread","update":{"sessionUpdate":"agent_message_chunk","content":{
            "type":"text","text":"Bridge ready."
        }}
    }}))
}

fn assert_refusal(result: &Value, code: &str, reason: Option<&str>) {
    assert_eq!(result["isError"], true);
    assert_eq!(client::payload(result)["code"], code);
    assert_eq!(client::payload(result)["refusal"].as_str(), reason);
}
