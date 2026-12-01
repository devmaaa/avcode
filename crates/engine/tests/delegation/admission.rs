use avcode_engine::ScriptDelegationMatch;
use avcode_events::{
    DelegationErrorCode as Code, DelegationRefusal as Refusal, PermissionModeCause,
    PermissionResolver, ToolKind,
};

use super::*;

#[tokio::test]
async fn permission_modes_and_the_exact_thread_grant_control_launch() {
    for mode in PermissionMode::ALL {
        let one = launch(Script::new(), "one", request("one", Harness::Codex));
        let two = launch(
            report(one, "one"),
            "two",
            request("two", Harness::ClaudeCode),
        );
        let script = report(two, "two").on_wake(Script::new());
        let mut app = App::start(EngineConfig::default().script("parent", script));
        let root = app.root("parent", mode).await;
        let call = app
            .entry(&root, |entry| match &entry.event {
                ThreadEvent::ToolCall(call) if call.kind == ToolKind::Delegate => {
                    Some(call.clone())
                }
                _ => None,
            })
            .await;
        let permission = app.permission(&root, &call.id.0).await;
        if matches!(mode, PermissionMode::Ask | PermissionMode::AcceptEdits) {
            app.answer(&root, permission, "always");
        }
        let one = app.reply(&root, "one").await;
        let two = app.reply(&root, "two").await;
        if mode == PermissionMode::ReadOnly {
            for refusal in [one.unwrap_err(), two.unwrap_err()] {
                assert_eq!(refusal.code, Code::PermissionCeiling);
                assert_eq!(refusal.refusal, Some(Refusal::ReadOnly));
            }
            assert_eq!(app.summaries().await.len(), 1);
        } else {
            assert_eq!(delegated(one).effective_mode, mode);
            assert_eq!(delegated(two).effective_mode, mode);
            let resolutions: Vec<_> = app
                .live(&root)
                .into_iter()
                .filter_map(|entry| match entry.event {
                    ThreadEvent::PermissionResolved { by, .. } => Some(by),
                    _ => None,
                })
                .collect();
            let expected = if matches!(mode, PermissionMode::Ask | PermissionMode::AcceptEdits) {
                [PermissionResolver::Person, PermissionResolver::Grant]
            } else {
                [PermissionResolver::Mode, PermissionResolver::Mode]
            };
            assert_eq!(resolutions, expected);
        }
    }
}

#[tokio::test]
async fn duplicate_pending_launch_shares_one_receipt_and_changed_input_conflicts() {
    let original = request("shared", Harness::Antigravity);
    let first = launch(Script::new(), "original", original.clone());
    let both = launch(first, "duplicate", original.clone());
    let mut changed = original;
    changed.task.push('!');
    let script = launch(both, "conflict", changed);
    let script = report(report(report(script, "conflict"), "original"), "duplicate");
    let mut app =
        App::start(EngineConfig::default().script("parent", script.on_wake(Script::new())));
    let root = app.root("parent", PermissionMode::Ask).await;
    assert_eq!(
        app.reply(&root, "conflict").await.unwrap_err().code,
        Code::RequestConflict
    );
    let request = app
        .entry(&root, |entry| match &entry.event {
            ThreadEvent::DelegationRequested(request) => Some(request.clone()),
            _ => None,
        })
        .await;
    let approval = app.permission(&root, &request.tool_call.0).await;
    app.answer(&root, approval, "allow");
    assert_eq!(
        app.reply(&root, "original").await,
        app.reply(&root, "duplicate").await
    );
    assert_eq!(app.summaries().await.len(), 2);
    let log = app.replay(&root).await;
    assert_eq!(
        log.iter()
            .filter(|entry| matches!(entry.event, ThreadEvent::DelegationRequested(_)))
            .count(),
        1
    );
    assert_eq!(
        log.iter()
            .filter(|entry| matches!(entry.event, ThreadEvent::DelegatedThreadLinked(_)))
            .count(),
        1
    );
}

#[tokio::test]
async fn policy_caps_by_the_parent_and_rejects_bad_selections_and_unowned_ids() {
    let mut wider = request("wide", Harness::Codex);
    wider.permission_mode = Some(PermissionMode::FullAccess);
    let mut model = request("model", Harness::Codex);
    model.model = Some("unsupported-model".into());
    let script = report(launch(Script::new(), "wide", wider), "wide");
    let script = report(launch(script, "model", model), "model");
    let script = report(
        submit(
            script,
            "missing",
            ScriptTool::Call(DelegationCall::Status {
                delegation: avcode_events::DelegationId("foreign-child".into()),
            }),
        ),
        "missing",
    );
    let script = report(
        submit(
            script,
            "capabilities",
            ScriptTool::Call(DelegationCall::Capabilities),
        ),
        "capabilities",
    );
    let mut app = App::start(EngineConfig::default().script("parent", script));
    let root = app.root("parent", PermissionMode::Ask).await;
    let asked = app
        .entry(&root, |entry| match &entry.event {
            ThreadEvent::DelegationRequested(request) => Some(request.clone()),
            _ => None,
        })
        .await;
    assert_eq!(asked.assignment.as_deref(), Some("Check wide"));
    assert_eq!(asked.selection.harness, Harness::Codex);
    assert_eq!(asked.requested_mode, PermissionMode::FullAccess);
    assert_eq!(asked.effective_mode, Some(PermissionMode::Ask));
    assert_eq!(asked.mode_narrowing, Some(PermissionModeCause::Parent));
    let id = app.permission(&root, &asked.tool_call.0).await;
    app.answer(&root, id, "reject");
    for (name, code) in [
        ("wide", Code::PersonRefused),
        ("model", Code::ModelUnsupported),
        ("missing", Code::NotFound),
    ] {
        assert_eq!(app.reply(&root, name).await.unwrap_err().code, code);
    }
    let DelegationAnswer::Capabilities(capabilities) =
        app.reply(&root, "capabilities").await.unwrap()
    else {
        panic!("expected capabilities");
    };
    assert_eq!(capabilities.permission_ceiling, PermissionMode::Ask);
    assert_eq!(
        (
            capabilities.remaining_root,
            capabilities.remaining_app,
            capabilities.remaining_cohort
        ),
        (3, 4, 6)
    );
    assert_eq!(capabilities.remaining_automatic_wakes, 6);
    assert!(capabilities.targets.iter().all(|target| {
        target.remaining == 2
            && target.permission_modes == [PermissionMode::ReadOnly, PermissionMode::Ask]
    }));
    assert_eq!(app.summaries().await.len(), 1);
    let log = app.replay(&root).await;
    assert_eq!(
        refusal_causes(&log),
        [Refusal::Person, Refusal::ModelUnsupported]
    );
}

#[tokio::test]
async fn the_live_child_narrows_and_has_no_delegation_tools() {
    let child = report(
        submit(
            Script::new(),
            "capabilities",
            ScriptTool::Call(DelegationCall::Capabilities),
        ),
        "capabilities",
    );
    let child = report(
        launch(child, "too-deep", request("too-deep", Harness::Codex)),
        "too-deep",
    );
    let child = gated(child, "narrow");
    let root_script = solo().delegation(ScriptDelegation::Hold);
    let config = EngineConfig::default()
        .script("parent", root_script)
        .delegation_script(Harness::Antigravity, "prepared-wait", child);
    let mut app = App::start(config);
    let root = app.root("parent", PermissionMode::FullAccess).await;
    let link = app.link(&root).await;
    assert_eq!(
        app.reply(&link.child, "capabilities")
            .await
            .unwrap_err()
            .code,
        Code::NoActiveTurn
    );
    assert_eq!(
        app.reply(&link.child, "too-deep")
            .await
            .unwrap_err()
            .refusal,
        Some(Refusal::Depth)
    );
    assert_eq!(
        refusal_causes(&app.replay(&link.child).await),
        [Refusal::Depth]
    );
    let approval = app.permission(&link.child, "narrow").await;
    let _ = app.engine.send(Command::SetPermissionMode {
        thread: root.clone(),
        request: None,
        mode: PermissionMode::ReadOnly,
    });
    app.entry(&link.child, |entry| match entry.event {
        ThreadEvent::PermissionModeChanged {
            cause: PermissionModeCause::Parent,
            effective: PermissionMode::ReadOnly,
            ..
        } => Some(()),
        _ => None,
    })
    .await;
    app.entry(&link.child, |entry| match &entry.event {
        ThreadEvent::PermissionResolved {
            id,
            by: PermissionResolver::Mode,
            outcome: PermissionOutcome::Selected { option },
        } if id == &approval && option.0 == "reject" => Some(()),
        _ => None,
    })
    .await;
    assert_eq!(
        app.result(&root, &link).await.outcome,
        avcode_events::DelegationOutcome::Completed
    );
}

fn launches(targets: &[Harness]) -> Script {
    let mut script = Script::new();
    for (index, &harness) in targets.iter().enumerate() {
        let key = index.to_string();
        script = report(launch(script, &key, request(&key, harness)), &key);
    }
    script.on_wake(Script::new())
}

#[tokio::test]
async fn count_limits_are_checked_by_root_harness_and_app() {
    use Harness::*;
    let hold = Script::new().delegation(ScriptDelegation::Hold);
    let config = EngineConfig::default()
        .script(
            "first",
            launches(&[Codex, Codex, Codex, ClaudeCode, Antigravity]),
        )
        .script("second", launches(&[ClaudeCode, Antigravity]))
        .delegation_script(Codex, "prepared-review", hold.clone())
        .delegation_script(ClaudeCode, "prepared-tests", hold);
    let mut app = App::start(config);
    let first = app.root("first", PermissionMode::FullAccess).await;
    assert_eq!(
        app.reply(&first, "2").await.unwrap_err().refusal,
        Some(Refusal::PerHarness)
    );
    assert_eq!(
        app.reply(&first, "4").await.unwrap_err().refusal,
        Some(Refusal::PerRoot)
    );
    let second = app.root("second", PermissionMode::FullAccess).await;
    assert!(app.reply(&second, "0").await.is_ok());
    assert_eq!(
        app.reply(&second, "1").await.unwrap_err().refusal,
        Some(Refusal::AppWide)
    );
    assert_eq!(
        refusal_causes(&app.replay(&first).await),
        [Refusal::PerHarness, Refusal::PerRoot]
    );
    assert_eq!(
        refusal_causes(&app.replay(&second).await),
        [Refusal::AppWide]
    );
    assert_eq!(
        app.summaries()
            .await
            .iter()
            .filter(|summary| summary.info.parent.is_some())
            .count(),
        4
    );
}

fn refusal_causes(log: &[ThreadLogEntry]) -> Vec<Refusal> {
    log.iter()
        .filter_map(|entry| match &entry.event {
            ThreadEvent::DelegationChanged {
                state: DelegationState::Rejected { error },
                ..
            } => error.refusal,
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn capabilities_report_the_binding_harness_root_and_app_limits() {
    use Harness::*;
    let first_script = query_capacity(launches(&[Codex, Codex]), "harness");
    let first_script = report(
        launch(first_script, "third", request("third", ClaudeCode)),
        "third",
    );
    let hold = Script::new().delegation(ScriptDelegation::Hold);
    let mut app = App::start(
        EngineConfig::default()
            .script("first", query_capacity(first_script, "root"))
            .script("second", query_capacity(launches(&[ClaudeCode]), "app"))
            .delegation_script(Codex, "prepared-review", hold.clone())
            .delegation_script(ClaudeCode, "prepared-tests", hold),
    );
    let first = app.root("first", PermissionMode::FullAccess).await;
    assert_capacity(&mut app, &first, "harness", Codex, [1, 2, 4, 0]).await;
    assert_capacity(&mut app, &first, "root", Antigravity, [0, 1, 3, 0]).await;
    let second = app.root("second", PermissionMode::FullAccess).await;
    assert_capacity(&mut app, &second, "app", Antigravity, [2, 0, 5, 0]).await;
}

fn query_capacity(script: Script, name: &str) -> Script {
    report(
        submit(script, name, ScriptTool::Call(DelegationCall::Capabilities)),
        name,
    )
}

async fn assert_capacity(
    app: &mut App,
    root: &ThreadId,
    name: &str,
    harness: Harness,
    expected: [u8; 4],
) {
    let DelegationAnswer::Capabilities(capacity) = app.reply(root, name).await.unwrap() else {
        panic!("expected capabilities");
    };
    let target = capacity
        .targets
        .iter()
        .find(|target| target.harness == harness)
        .unwrap();
    assert_eq!(
        [
            capacity.remaining_root,
            capacity.remaining_app,
            capacity.remaining_cohort,
            target.remaining
        ],
        expected,
        "{name}"
    );
}

#[tokio::test]
async fn turn_end_cancels_a_permission_and_a_late_allow_cannot_start_a_child() {
    let script = launch(
        Script::new(),
        "child",
        request("child", Harness::Antigravity),
    );
    let script = gated(script, "finish");
    let mut app = App::start(EngineConfig::default().script("parent", script));
    let root = app.root("parent", PermissionMode::Ask).await;
    let request = app
        .entry(&root, |entry| match &entry.event {
            ThreadEvent::DelegationRequested(request) => Some(request.clone()),
            _ => None,
        })
        .await;
    let launch = app.permission(&root, &request.tool_call.0).await;
    let finish = app.permission(&root, "finish").await;
    app.answer(&root, finish, "allow");
    app.end(&root, StopReason::Completed).await;
    app.answer(&root, launch, "allow");
    app.entry(&root, |entry| match &entry.event {
        ThreadEvent::DelegationChanged {
            state: DelegationState::Rejected { error },
            ..
        } if error.code == Code::NoActiveTurn => Some(()),
        _ => None,
    })
    .await;
    assert_eq!(app.summaries().await.len(), 1);
}

#[tokio::test]
async fn the_seventh_assignment_across_result_turns_is_refused() {
    let launch = launch(
        query_capacity(Script::new(), "capacity"),
        "child",
        request("repeat", Harness::Antigravity),
    );
    let branch = launch.delegation(ScriptDelegation::Branch {
        bind: "child".into(),
        outcome: ScriptDelegationMatch::Error(Code::LimitReached),
        matched: vec![message("cohort limit")],
        otherwise: Vec::new(),
    });
    let config = EngineConfig::default()
        .script("chain", branch.clone().on_wake(branch))
        .delegation_script(Harness::Antigravity, "prepared-wait", Script::new());
    let mut app = App::start(config);
    let root = app.root("chain", PermissionMode::AutoReview).await;
    app.entry(&root, |entry| match &entry.event {
        ThreadEvent::MessageChunk { text } if text == "cohort limit" => Some(()),
        _ => None,
    })
    .await;
    assert_eq!(app.summaries().await.len(), 7);
    let log = app.replay(&root).await;
    assert_eq!(refusal_causes(&log), [Refusal::PerCohort]);
    let last_capacity = log
        .iter()
        .rev()
        .find_map(|entry| {
            let ThreadEvent::MessageChunk { text } = &entry.event else {
                return None;
            };
            let (name, reply) = serde_json::from_str::<(String, DelegationReply)>(text).ok()?;
            match reply.ok()? {
                DelegationAnswer::Capabilities(capacity) if name == "capacity" => Some(capacity),
                _ => None,
            }
        })
        .unwrap();
    assert_eq!(last_capacity.remaining_cohort, 0);
    assert_eq!(last_capacity.remaining_root, 3);
    assert_eq!(last_capacity.remaining_app, 4);
    assert!(
        last_capacity
            .targets
            .iter()
            .all(|target| target.remaining == 0)
    );
    assert_eq!(
        log.iter()
            .filter(|entry| matches!(&entry.event,
        ThreadEvent::DelegationWakeChanged(wake) if wake.state == WakeState::Delivered))
            .count(),
        6
    );
}
