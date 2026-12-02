//! An explicit registration rejection is handled before the prompt is sent.

use super::*;

#[tokio::test]
async fn claude_continues_if_the_launcher_explicitly_rejects_the_registration_flag() {
    setup(DriverSpec::Claude, |path| {
        let mut first = plans::plan(path, &DriverSpec::Claude, Vec::new(), false);
        let mut second = first.clone();
        let args = second["args"].as_array_mut().unwrap();
        let first_flag = args.iter().position(|arg| arg == "--mcp-config").unwrap();
        let session_flag = args.iter().position(|arg| arg == "--session-id").unwrap();
        args.drain(first_flag..session_flag);
        second["steps"].as_array_mut().unwrap().remove(2);
        first["steps"] = json!([
            {"write":{"path":"ticket","text":"{{mcp_config}}"}},
            {"replace_plan":second},
            {"stderr":"error: unknown option '--mcp-config'\n"},
            {"exit":1}
        ]);
        first
    })
    .await;
}

#[tokio::test]
async fn codex_continues_if_thread_setup_explicitly_rejects_the_server_override() {
    setup(DriverSpec::Codex, |path| {
        let mut plan = plans::plan(path, &DriverSpec::Codex, Vec::new(), false);
        let steps = plan["steps"].as_array_mut().unwrap();
        let mut ordinary = steps[3].clone();
        ordinary["expect_subset"]["id"] = json!(3);
        ordinary["expect"]["params"] = ordinary["expect_subset"]["params"].clone();
        ordinary["expect"]["params"]["config"]["sandbox_workspace_write"] = json!({
            "writable_roots":[],"network_access":false,"exclude_tmpdir_env_var":true,"exclude_slash_tmp":true
        });
        ordinary["expect"]["method"] = json!("thread/start");
        ordinary["expect"]["id"] = json!(3);
        ordinary.as_object_mut().unwrap().remove("expect_subset");
        steps[5] = increment_reply(&steps[5], 3);
        steps[6]["expect_subset"]["id"] = json!(4);
        steps[7] = increment_reply(&steps[7], 4);
        steps.splice(5..5, [
            save_ticket(),
            plans::stdout(&json!({"id":2,"error":{"code":-32602,"message":"Unsupported mcp_servers override"}})),
            ordinary,
        ]);
        plan
    }).await;
}

#[tokio::test]
async fn antigravity_continues_if_session_setup_explicitly_rejects_the_server_list() {
    setup(DriverSpec::Antigravity, |path| {
        let mut first = plans::plan(path, &DriverSpec::Antigravity, Vec::new(), false);
        let mut second = first.clone();
        let steps = second["steps"].as_array_mut().unwrap();
        steps.remove(3);
        steps[2]["expect_subset"]["params"]["mcpServers"] = json!([]);
        let steps = first["steps"].as_array_mut().unwrap();
        steps.truncate(4);
        steps.extend([
            save_ticket(),
            json!({"replace_plan":second}),
            plans::stdout(&json!({"jsonrpc":"2.0","id":2,"error":{"code":-32602,"message":"mcpServers are not supported"}})),
        ]);
        first
    }).await;
}

async fn setup(driver: DriverSpec, plan: impl FnOnce(&Path) -> Value) {
    let directory = scratch();
    let path = directory.path().canonicalize().unwrap();
    let executable = prepare_home(&path);
    fs::write(path.join("replay.json"), plan(&path).to_string()).unwrap();
    let (engine, mut events) = start(config(&path, &executable)).unwrap();
    engine
        .send(Command::StartThread {
            choice: Default::default(),
            request: RequestId(1),
            driver,
            parent: None,
            working_directory: Some(path.to_str().unwrap().into()),
            initial_prompt: Some(plans::PROMPT.into()),
            permission_mode: PermissionMode::Ask,
        })
        .unwrap();
    let EngineEvent::ThreadStarted { thread, .. } = next(&mut events).await else {
        panic!("expected the thread to start");
    };
    let mut replay = Replay {
        directory,
        engine,
        events,
        root: thread.id,
        observed: Vec::new(),
    };
    replay.finished_root().await;
    assert_eq!(replay.observed.iter().filter(|event| matches!(event,
        EngineEvent::Thread { entry, .. } if entry.event == ThreadEvent::ToolServerUnavailable
    )).count(), 1);
    assert!(!replay.registration().exists());
    replay.check_home();
}

fn increment_reply(step: &Value, id: u64) -> Value {
    let mut value: Value = serde_json::from_str(step["stdout"].as_str().unwrap()).unwrap();
    value["id"] = json!(id);
    plans::stdout(&value)
}
