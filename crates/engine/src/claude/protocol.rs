//! Stdin messages for Claude Code's stream-json protocol.
//! The control envelope, permission payloads and interrupt use the protocol
//! observed by pandacode and Zeron.

use avcode_events::{
    PermissionOption, PermissionOptionId, PermissionOptionKind, PermissionOutcome,
};
use serde_json::{Value, json};

use super::{Mode, translate::Permission};

pub(super) const INITIALIZE_ID: &str = "avcode-initialize";
const ALLOW: &str = "allow_once";
pub(super) const REJECT: &str = "reject_once";
const ALWAYS: &str = "allow_always";
pub(super) const MODE_ID_PREFIX: &str = "avcode-set-mode-";
pub(super) const CHOICE_ID_PREFIX: &str = "avcode-set-choice-";

pub(super) fn prompt(text: &str, id: &str) -> Value {
    json!({
        "type": "user",
        "uuid": id,
        "message": { "role": "user", "content": text },
        "parent_tool_use_id": null,
    })
}

pub(super) fn initialize() -> Value {
    json!({
        "type": "control_request",
        "request_id": INITIALIZE_ID,
        "request": { "subtype": "initialize", "hooks": null },
    })
}

pub(super) fn interrupt_id(prompt_id: &str) -> String {
    format!("avcode-interrupt-{prompt_id}")
}

pub(super) fn interrupt(id: &str) -> Value {
    json!({
        "type": "control_request",
        "request_id": id,
        "request": { "subtype": "interrupt" },
    })
}

pub(super) fn set_permission_mode(id: &str, mode: Mode) -> Value {
    json!({
        "type": "control_request",
        "request_id": id,
        "request": { "subtype": "set_permission_mode", "mode": mode.argument() },
    })
}

/// Switches the live process to a model; `None` returns to Claude Code's default.
pub(super) fn set_model(id: &str, model: Option<&str>) -> Value {
    json!({
        "type": "control_request",
        "request_id": id,
        "request": { "subtype": "set_model", "model": model },
    })
}

/// Sets the reasoning effort as a flag-layer setting for this process only;
/// `None` clears it. The person's settings files are left alone.
pub(super) fn set_effort(id: &str, level: Option<&str>) -> Value {
    json!({
        "type": "control_request",
        "request_id": id,
        "request": { "subtype": "apply_flag_settings", "settings": { "effortLevel": level } },
    })
}

pub(super) fn permission_options(grant: bool) -> Vec<PermissionOption> {
    let mut options = vec![
        PermissionOption {
            id: PermissionOptionId::new(ALLOW),
            label: "Allow once".into(),
            kind: PermissionOptionKind::AllowOnce,
        },
        PermissionOption {
            id: PermissionOptionId::new(REJECT),
            label: "Reject once".into(),
            kind: PermissionOptionKind::RejectOnce,
        },
    ];
    if grant {
        options.insert(
            1,
            PermissionOption {
                id: PermissionOptionId::new(ALWAYS),
                label: "Always allow in this thread".into(),
                kind: PermissionOptionKind::AllowAlways,
            },
        );
    }
    options
}

pub(super) fn permission_answer(permission: &Permission, outcome: &PermissionOutcome) -> Value {
    if matches!(outcome, PermissionOutcome::Selected { option } if option.0 == ALLOW || option.0 == ALWAYS)
    {
        allow_permission(permission)
    } else {
        deny_permission(&permission.request_id)
    }
}

pub(super) fn allow_permission(permission: &Permission) -> Value {
    control_success(
        &permission.request_id,
        &json!({"behavior": "allow", "updatedInput": permission.input}),
    )
}

pub(super) fn deny_permission(id: &str) -> Value {
    control_success(
        id,
        &json!({
            "behavior": "deny", "message": "Permission was rejected in avcode.",
        }),
    )
}

pub(super) fn control_success(id: &str, response: &Value) -> Value {
    json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": id,
            "response": response,
        }
    })
}

pub(super) fn unsupported_control(id: &str) -> Value {
    json!({
        "type": "control_response",
        "response": {
            "subtype": "error",
            "request_id": id,
            "error": "avcode does not support this control request."
        },
    })
}
