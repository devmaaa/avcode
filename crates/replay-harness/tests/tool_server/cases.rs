use super::*;
use avcode_events::{DelegationState, EngineMessageSource, WakeState};
use std::sync::{Mutex, Once};

static LOG: Log = Log(Mutex::new(Vec::new()));
static RECORD_LOGS: Once = Once::new();

struct Log(Mutex<Vec<u8>>);

impl log::Log for Log {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        use std::io::Write;
        writeln!(self.0.lock().unwrap(), "{}", record.args()).unwrap();
    }

    fn flush(&self) {}
}

#[tokio::test]
async fn claude_delegates_over_its_stdio_registration_and_receives_the_wake() {
    end_to_end(DriverSpec::Claude, Some("mcp__catalog__avcode_delegate")).await;
}

#[tokio::test]
async fn codex_delegates_over_its_stdio_thread_override_and_receives_the_wake() {
    end_to_end(DriverSpec::Codex, None).await;
}

#[tokio::test]
async fn antigravity_delegates_over_its_acp_stdio_entry_and_receives_the_wake() {
    end_to_end(DriverSpec::Antigravity, None).await;
}

async fn end_to_end(driver: DriverSpec, foreign_grant: Option<&str>) {
    RECORD_LOGS.call_once(|| {
        log::set_logger(&LOG).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
    });
    let mut plan = vec![save_ticket()];
    plan.extend(plans::driver_permissions(&driver));
    let source = match driver {
        DriverSpec::Claude => "claude",
        DriverSpec::Codex => "codex",
        DriverSpec::Antigravity => "acp",
        _ => panic!("expected a harness driver"),
    };
    plan.push(json!({"mcp_start":source}));
    plan.extend(client::handshake());
    let assignment = json!({"title":"字".repeat(120),"assignment":"Review the change."});
    plan.extend([
        client::send(client::tool(4, "delegate", assignment.clone(), true)),
        client::progress(4),
        client::launched(4, "delegation"),
        json!("mcp_close"),
        json!({"mcp_start":source}),
    ]);
    plan.extend(client::handshake());
    plan.extend([
        client::send(client::tool(5, "delegate", assignment, false)),
        client::launched(5, "delegation"),
        client::send(client::tool(3, "capabilities", json!({}), false)),
        client::success(
            3,
            &json!({"targets":[{"harness":"codex","models":["review"]}],"permission_ceiling":"ask"}),
        ),
        client::send(client::tool(
            6,
            "status",
            json!({"delegation_id":"{{delegation}}"}),
            false,
        )),
        client::receive(json!({"id":6,"result":{"isError":false}})),
        json!("mcp_close"),
    ]);
    let mut replay = Replay::start(
        driver.clone(),
        PermissionMode::Ask,
        plan,
        true,
        completed_child(),
    )
    .await;
    let secret = answer_harness_permissions(&mut replay, &driver, foreign_grant).await;
    let (id, options) = replay.wait_permission(Some("avcode:delegate")).await;
    assert!(matches!(
        fs::metadata(replay.registration()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound
    ));
    replay.answer_permission(id, options, PermissionOptionKind::AllowOnce);
    replay.finished_root().await;
    replay.finished_root().await;
    while !replay.observed.iter().any(wake_delivered) {
        replay.next().await;
    }
    verify_wake(&replay);
    verify_driver_allows(&replay, &driver);
    replay.check_home();
    replay.engine.shutdown();
    assert_capability_absent(&replay, &secret);
}

async fn answer_harness_permissions(
    replay: &mut Replay,
    driver: &DriverSpec,
    foreign_grant: Option<&str>,
) -> Vec<u8> {
    let earlier_permissions: &[PermissionOptionKind] = match driver {
        DriverSpec::Antigravity => &[
            PermissionOptionKind::RejectOnce,
            PermissionOptionKind::AllowOnce,
        ],
        DriverSpec::Codex => &[PermissionOptionKind::RejectOnce],
        _ => &[],
    };
    for choice in earlier_permissions {
        replay.permission(*choice, None).await;
    }
    let (id, options) = replay.wait_permission(foreign_grant).await;
    let secret = fs::read(replay.registration()).unwrap();
    let foreign_choice = if *driver == DriverSpec::Claude {
        PermissionOptionKind::AllowOnce
    } else {
        PermissionOptionKind::RejectOnce
    };
    replay.answer_permission(id, options, foreign_choice);
    secret
}

fn verify_driver_allows(replay: &Replay, driver: &DriverSpec) {
    let tools: Vec<_> = replay
        .observed
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Thread { entry, .. } => match &entry.event {
                ThreadEvent::ToolServerPermissionAllowed { tool } => Some(tool.as_str()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    if *driver == DriverSpec::Antigravity {
        assert!(tools.is_empty());
    } else {
        assert_eq!(tools, ["avcode_delegate"]);
    }
}

fn wake_delivered(event: &EngineEvent) -> bool {
    matches!(event, EngineEvent::Thread { entry, .. }
        if matches!(&entry.event, ThreadEvent::DelegationWakeChanged(wake) if wake.state == WakeState::Delivered))
}

fn verify_wake(replay: &Replay) {
    let mut links = 0;
    let mut delivered = false;
    let mut source = false;
    let mut child_text = false;
    for event in &replay.observed {
        let EngineEvent::Thread { thread, entry } = event else {
            continue;
        };
        match &entry.event {
            ThreadEvent::DelegatedThreadLinked(_) => links += 1,
            ThreadEvent::DelegationWakeChanged(wake) if wake.state == WakeState::Delivered => {
                delivered = true;
            }
            ThreadEvent::EngineMessage {
                source: EngineMessageSource::DelegationResults { .. },
                text,
            } => {
                assert!(text.contains(CHILD_TEXT));
                source = true;
            }
            ThreadEvent::MessageChunk { text } if thread != &replay.root && text == CHILD_TEXT => {
                child_text = true;
            }
            ThreadEvent::DelegationChanged {
                state: DelegationState::Rejected { error },
                ..
            } => panic!("launch failed: {error:?}"),
            _ => {}
        }
    }
    assert_eq!(links, 1);
    assert!(source && delivered && child_text);
}

fn assert_capability_absent(replay: &Replay, secret: &[u8]) {
    let hex: String = secret.iter().map(|byte| format!("{byte:02x}")).collect();
    let check = |bytes: &[u8]| {
        assert!(!bytes.windows(secret.len()).any(|window| window == secret));
        assert!(
            !bytes
                .windows(hex.len())
                .any(|window| window == hex.as_bytes())
        );
    };
    check(&serde_json::to_vec(&replay.observed).unwrap());
    check(&LOG.0.lock().unwrap());
    for path in [
        "threads.sqlite",
        "threads.sqlite-wal",
        "threads.sqlite-shm",
        "replay.json",
        "mcp-replay-error",
    ] {
        if let Ok(bytes) = fs::read(replay.directory.path().join(path)) {
            check(&bytes);
        }
    }
}

#[tokio::test]
async fn claude_reports_only_the_failed_registration_it_was_given() {
    let init = |name: &str| {
        plans::stdout(&json!({
            "type":"system","subtype":"init","session_id":"{{session}}",
            "permissionMode":"default","mcp_servers":[{"name":name,"status":"failed"}]
        }))
    };
    let mut replay = Replay::with_targets(
        DriverSpec::Claude,
        PermissionMode::Ask,
        vec![
            init("other-registration"),
            init("{{mcp_server}}"),
            init("{{mcp_server}}"),
        ],
        false,
        [(Harness::Codex, completed_child())],
    )
    .await;
    replay.finished_root().await;
    assert_eq!(replay.observed.iter().filter(|event| matches!(
        event,
        EngineEvent::Thread { entry, .. } if entry.event == ThreadEvent::ToolServerUnavailable
    )).count(), 1);
}
