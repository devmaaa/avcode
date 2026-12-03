use serde_json::{Value, json};

use super::*;

#[test]
fn command_scope_and_network_context_are_checked() {
    let normal = json!({"kind":"command","command":"printf ready","cwd":"/prepared","environmentId":"local"});
    assert_eq!(command(&normal), Ok(()));
    for key in ["command", "cwd", "environmentId", "kind"] {
        for bad in [json!(false), json!(""), json!({})] {
            let mut input = normal.clone();
            input[key] = bad;
            assert!(command(&input).is_err(), "{key}");
        }
        if matches!(key, "command" | "cwd") {
            let mut moved = normal.clone();
            moved["newAction"] = moved.as_object_mut().unwrap().remove(key).unwrap();
            assert!(command(&moved).is_err(), "{key} moved");
        }
    }
    for protocol in ["https", "socks5Udp"] {
        assert_eq!(
            command(&json!({"networkApprovalContext":{"host":"example.test","protocol":protocol}})),
            Ok(())
        );
    }
    for context in [
        json!({"host":"example.test"}),
        json!({"host":"example.test","protocol":1}),
        json!({"host":"example.test","protocol":"unknown"}),
        json!({"host":"https://example.test","protocol":"https"}),
    ] {
        let mut scoped = normal.clone();
        scoped["networkApprovalContext"] = context;
        assert!(command(&scoped).is_err());
    }
    let conflict = crate::permission_contract::decode(
        br#"{"params":{"command":"one","cwd":"/old","cwd":"/new"}}"#,
    )
    .unwrap();
    assert!(command(&conflict["params"]).is_err());
}

#[test]
fn patches_require_the_path_kind_and_body_and_check_the_write_root() {
    for kind in [
        json!({"type":"add"}),
        json!({"type":"delete"}),
        json!({"type":"update","move_path":"/prepared/b"}),
    ] {
        let patch = json!({"path":"/prepared/a","kind":kind,"diff":"a"});
        assert!(patch_shape(&patch));
        for key in ["path", "kind", "diff"] {
            let mut changed = patch.clone();
            changed[key] = Value::Null;
            assert!(!patch_shape(&changed), "{key}");
        }
    }
    assert_eq!(file(&json!({"grantRoot":"/prepared"}), true), Ok(()));
    assert!(file(&json!({"grantRoot":"/prepared"}), false).is_err());
    assert!(file(&json!({"grantRoot":42}), true).is_err());
}

#[test]
fn profile_is_granted_only_when_well_formed_and_nonempty() {
    let requested = json!({"network":{"enabled":true},"fileSystem":{"read":["/prepared"]}});
    let input = json!({"cwd":"/prepared","permissions":requested});
    assert_eq!(additional(&input), Ok(requested.clone()));
    for permissions in [
        json!({}),
        json!({"network":{"enabled":1}}),
        json!({"network":{"enabled":false}}),
        json!({"fileSystem":{"read":[]}}),
        json!({"fileSystem":{"write":["relative"]}}),
        json!({"fileSystem":{"future":["/prepared"]}}),
    ] {
        assert!(additional(&json!({"cwd":"/prepared","permissions":permissions})).is_err());
    }
    let kind = Kind::AdditionalPermissions(additional(&input));
    let id = super::super::protocol::request_id(&json!("scope")).unwrap();
    for (option, profile) in [("accept", requested), ("decline", json!({}))] {
        let outcome = avcode_events::PermissionOutcome::Selected {
            option: avcode_events::PermissionOptionId::new(option),
        };
        assert_eq!(
            kind.answer(&id, &outcome),
            json!({"id":"scope","result":{"scope":"turn","permissions":profile}})
        );
    }
}
