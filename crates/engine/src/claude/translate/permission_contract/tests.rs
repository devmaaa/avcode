use serde_json::{Value, json};

use super::describe;

#[test]
fn built_in_tools_require_their_defining_input() {
    for (tool, input, required) in [
        ("Bash", json!({"command":"printf ready"}), &["command"][..]),
        (
            "PowerShell",
            json!({"command":"Write-Output ready"}),
            &["command"],
        ),
        ("Read", json!({"file_path":"/prepared/a"}), &["file_path"]),
        (
            "Write",
            json!({"file_path":"/prepared/a","content":""}),
            &["file_path", "content"],
        ),
        (
            "Edit",
            json!({"file_path":"/prepared/a","old_string":"a","new_string":""}),
            &["file_path", "old_string", "new_string"],
        ),
        (
            "MultiEdit",
            json!({"file_path":"/prepared/a","edits":[{"old_string":"a","new_string":""}]}),
            &["file_path", "edits"],
        ),
        (
            "NotebookRead",
            json!({"notebook_path":"/prepared/a"}),
            &["notebook_path"],
        ),
        (
            "NotebookEdit",
            json!({"notebook_path":"/prepared/a","new_source":"a"}),
            &["notebook_path", "new_source"],
        ),
        ("Glob", json!({"pattern":"*.md"}), &["pattern"]),
        ("Grep", json!({"pattern":"prepared"}), &["pattern"]),
        ("ToolSearch", json!({"query":"prepared"}), &["query"]),
        (
            "WebFetch",
            json!({"url":"https://example.test","prompt":"Read the title"}),
            &["url", "prompt"],
        ),
        ("WebSearch", json!({"query":"prepared"}), &["query"]),
        (
            "TodoWrite",
            json!({"todos":[{"content":"prepare","status":"pending","activeForm":"Preparing"}]}),
            &["todos"],
        ),
        (
            "TaskCreate",
            json!({"subject":"Review","description":"prepared"}),
            &["subject", "description"],
        ),
        (
            "TaskUpdate",
            json!({"taskId":"one","status":"completed"}),
            &["taskId"],
        ),
        ("TaskList", json!({}), &[]),
        (
            "Agent",
            json!({"description":"Review","prompt":"inspect notes"}),
            &["description", "prompt"],
        ),
        (
            "Task",
            json!({"description":"Review","prompt":"inspect notes"}),
            &["description", "prompt"],
        ),
        ("EnterPlanMode", json!({}), &[]),
        ("Skill", json!({"skill":"test"}), &["skill"]),
    ] {
        let check = |value: Value| describe(&json!({"tool_name":tool,"input":value}), tool);
        assert_eq!(check(input.clone()), Ok(()), "{tool}");
        for key in required {
            let mut missing = input.clone();
            let value = missing.as_object_mut().unwrap().remove(*key).unwrap();
            assert!(check(missing.clone()).is_err(), "{tool} {key} missing");
            missing["futureKey"] = value;
            assert!(check(missing).is_err(), "{tool} {key} moved");
            let mut invalid = input.clone();
            invalid[*key] = json!(false);
            assert!(check(invalid).is_err(), "{tool} {key} mistyped");
        }
    }
}

#[test]
fn exact_mcp_identity_and_unambiguous_input_are_required() {
    for (name, input, valid) in [
        ("mcp__server__inspect", json!({}), true),
        ("mcp__server__inspect", json!({"futureArg":1}), true),
        ("mcp__server__", json!({}), false),
        ("UnknownTool", json!({"command":"printf ready"}), false),
        ("Write", json!({"file_path":"", "content":""}), false),
        ("Read", json!({"offset":1}), false),
        ("Bash", json!({"cmd":"printf ready"}), false),
        (
            "WebFetch",
            json!({"url":"file:///prepared/a","prompt":"title"}),
            false,
        ),
    ] {
        assert_eq!(
            describe(&json!({"tool_name":name,"input":input}), name).is_ok(),
            valid
        );
    }
    let request = crate::permission_contract::decode(
        br#"{"tool_name":"Bash","input":{"command":"one","command":"two"}}"#,
    );
    assert!(describe(&request.unwrap(), "Bash").is_err());
}
