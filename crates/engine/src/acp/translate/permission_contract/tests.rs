use serde_json::{Value, json};

use super::Evidence;

#[test]
fn each_acp_kind_checks_its_action_and_any_supplied_name() {
    for (kind, input, locations, content) in [
        (
            "execute",
            json!({"command":"printf prepared","cwd":"/prepared"}),
            None,
            None,
        ),
        ("read", json!({"path":"/prepared/a"}), None, None),
        (
            "edit",
            json!({"path":"/prepared/a"}),
            None,
            Some(json!([{"type":"diff","path":"/prepared/a","oldText":"previous","newText":""}])),
        ),
        ("delete", json!({"path":"/prepared/a"}), None, None),
        (
            "move",
            json!({"from":"/prepared/a","to":"/prepared/b"}),
            None,
            None,
        ),
        ("search", json!({"pattern":"needle"}), None, None),
        ("fetch", json!({"url":"https://example.test"}), None, None),
        ("think", json!({"plan":"Review"}), None, None),
        ("switch_mode", json!({"mode":"review"}), None, None),
        ("other", json!({}), None, None),
        (
            "read",
            Value::Null,
            Some(json!([{"path":"/prepared/a"}])),
            None,
        ),
    ] {
        let mut tool = json!({"name":"test_tool","kind":kind,"toolCallId":"test"});
        if !input.is_null() {
            tool["rawInput"] = input;
        }
        if let Some(locations) = locations {
            tool["locations"] = locations;
        }
        if let Some(content) = content {
            tool["content"] = content;
        }
        let check = |value: &Value| {
            let mut state = Evidence::default();
            state.update(value, serde_json::from_value(value["kind"].clone()).ok());
            state.describe(None)
        };
        assert_eq!(check(&tool), Ok(()), "{kind}");
        for key in [
            "name",
            "kind",
            if kind == "edit" {
                "content"
            } else if tool.get("locations").is_some() {
                "locations"
            } else {
                "rawInput"
            },
        ] {
            let mut missing = tool.clone();
            let former = missing.as_object_mut().unwrap().remove(key).unwrap();
            let optional = key == "name" || (kind == "other" && key == "rawInput");
            assert_eq!(check(&missing).is_ok(), optional, "{kind} {key} missing");
            missing["unknown"] = former;
            assert_eq!(check(&missing).is_ok(), key == "name", "{kind} {key} moved");
            let mut invalid = tool.clone();
            invalid[key] = Value::Null;
            assert!(check(&invalid).is_err(), "{kind} {key} null");
        }
    }
}

#[test]
fn sparse_updates_inherit_and_invalid_fields_poison_earlier_evidence() {
    let start = json!({"name":"run_command","kind":"execute","rawInput":{"command":"printf early","cwd":"/prepared"}});
    for (update, valid) in [
        (json!({"status":"pending"}), true),
        (json!({"rawInput":null}), false),
        (
            json!({"rawInput":{"command":"one","CommandLine":"two"}}),
            false,
        ),
        (json!({"newInput":{"command":"printf later"}}), false),
        (json!({"name":"different"}), false),
        (json!({"kind":"future"}), false),
    ] {
        let mut state = Evidence::default();
        state.update(&start, Some(avcode_events::ToolKind::Execute));
        state.update(&update, serde_json::from_value(update["kind"].clone()).ok());
        assert_eq!(state.describe(None).is_ok(), valid, "{update}");
    }
}
