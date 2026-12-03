//! A command approval keeps the action's kind, and only a plain command is
//! offered as a typed command the review can be complete with.

use super::*;

fn approval(kind: &Value) -> (Option<Value>, Option<avcode_events::PermissionTarget>) {
    let trace = replay(
        &json!({"id":23,"method":"item/commandExecution/requestApproval","params":{
            "threadId":"codex-thread","turnId":"turn-1","itemId":"normal",
            "command":"ls","cwd":"/prepared","environmentId":"local","kind":kind,
        }})
        .to_string(),
        "turn-1",
    );
    let Some(Action::Approve(approval)) = &trace[0].action else {
        panic!("the approval was declined");
    };
    let raw = events(&trace).find_map(|event| match event {
        ThreadEvent::ToolCall(call) => call.raw_input.as_deref(),
        ThreadEvent::ToolCallUpdate(update) => update.raw_input.as_deref(),
        _ => None,
    });
    (
        raw.map(|raw| serde_json::from_str::<Value>(raw).unwrap()),
        approval.details.target.clone(),
    )
}

#[test]
fn an_approval_keeps_its_kind_and_types_only_a_plain_command() {
    use avcode_events::{PermissionDescription, PermissionTarget};
    let (raw, target) = approval(&json!("command"));
    assert_eq!(raw.unwrap()["kind"], "command");
    assert!(matches!(target,
        Some(PermissionTarget::Review {
            description: PermissionDescription::Described { .. },
            target: Some(target), ..
        }) if matches!(target.as_ref(), PermissionTarget::CommandLine { command } if command == "ls")
    ));
    for kind in [
        Value::Null,
        json!("writeStdin"),
        json!("humanCommand"),
        json!("somethingNew"),
    ] {
        let (raw, target) = approval(&kind);
        let raw = raw.unwrap();
        assert_eq!(raw["kind"], kind);
        assert_eq!(raw["command"], "ls");
        assert!(
            matches!(
                target,
                Some(PermissionTarget::Review {
                    description: PermissionDescription::Undescribed { .. },
                    ..
                })
            ),
            "{kind}"
        );
    }
}

#[test]
fn an_omitted_command_folder_inherits_only_the_owned_local_turn() {
    use avcode_events::{PermissionDescription, PermissionTarget};
    for (scope, expected) in [
        (json!({}), true),
        (json!({"cwd":null}), false),
        (json!({"cwd":{"path":"/someone-else"}}), false),
        (json!({"environmentId":"remote"}), false),
    ] {
        let mut translator = Translator::new("codex-thread".into(), "turn-1".into())
            .with_working_folder("/prepared");
        let mut params = json!({
            "threadId":"codex-thread","turnId":"turn-1","itemId":"check","command":"ls"
        });
        params
            .as_object_mut()
            .unwrap()
            .extend(scope.as_object().unwrap().clone());
        let update = translator.translate(Message::Request {
            id: RequestId::Number(1_u64.into()),
            method: "item/commandExecution/requestApproval".into(),
            params,
        });
        let Some(Action::Approve(approval)) = update.action else {
            panic!("missing request")
        };
        assert_eq!(
            matches!(
                approval.details.target,
                Some(PermissionTarget::Review {
                    description: PermissionDescription::Described { .. },
                    ..
                })
            ),
            expected
        );
        if expected {
            let [ThreadEvent::ToolCall(call)] = update.events.as_slice() else {
                panic!("missing tool")
            };
            let input: Value = serde_json::from_str(call.raw_input.as_deref().unwrap()).unwrap();
            assert_eq!(input["cwd"], "/prepared");
            assert!(call.content.iter().any(
                |part| matches!(part, ToolCallContent::Text { text } if text.contains("inherited"))
            ));
        }
    }
}
