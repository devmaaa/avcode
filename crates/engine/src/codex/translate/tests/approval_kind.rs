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
    for kind in [json!("command"), Value::Null] {
        let (raw, target) = approval(&kind);
        assert_eq!(raw.as_ref().map(|raw| &raw["kind"]), Some(&kind));
        assert!(
            matches!(target, Some(avcode_events::PermissionTarget::CommandLine { ref command }) if command == "ls"),
            "{kind}"
        );
    }
    for kind in ["writeStdin", "humanCommand", "somethingNew"] {
        let (raw, target) = approval(&json!(kind));
        let raw = raw.unwrap();
        assert_eq!(raw["kind"], kind);
        assert_eq!(raw["command"], "ls", "every field is still shown");
        assert_eq!(target, None, "{kind} is not offered as a command line");
    }
}
