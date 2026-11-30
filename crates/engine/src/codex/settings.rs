//! Explicit sandbox, approval policy and reviewer for each permission mode.

use avcode_events::PermissionMode;
use serde_json::{Value, json};

use super::error::Error;
use super::protocol::identity;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sandbox {
    ReadOnly,
    WorkspaceWrite,
    FullAccess,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Settings {
    sandbox: Sandbox,
    pub(super) policy: &'static str,
    pub(super) reviewer: &'static str,
}

const MODES: [PermissionMode; 4] = [
    PermissionMode::ReadOnly,
    PermissionMode::Ask,
    PermissionMode::AutoReview,
    PermissionMode::FullAccess,
];

impl Settings {
    pub(super) fn for_mode(mode: PermissionMode) -> Self {
        use PermissionMode::*;
        let (sandbox, policy, reviewer) = match mode {
            ReadOnly | Unknown => (Sandbox::ReadOnly, "never", "user"),
            Ask | AcceptEdits => (Sandbox::WorkspaceWrite, "untrusted", "user"),
            AutoReview => (Sandbox::WorkspaceWrite, "on-request", "auto_review"),
            FullAccess => (Sandbox::FullAccess, "never", "user"),
        };
        Self {
            sandbox,
            policy,
            reviewer,
        }
    }

    pub(super) fn thread_id(
        self,
        result: &Value,
        method: &'static str,
        cwd: &str,
    ) -> Result<String, Error> {
        let id = identity(&result["thread"], "id").ok_or(Error::Protocol(method))?;
        self.validate_report(result, "sandbox", method, cwd)?;
        Ok(id.to_owned())
    }

    pub(super) fn validate_report(
        self,
        result: &Value,
        sandbox_key: &str,
        method: &'static str,
        cwd: &str,
    ) -> Result<(), Error> {
        if result["cwd"] != cwd
            || !result["activePermissionProfile"].is_null()
            || !optional_workspace_roots(result.get("runtimeWorkspaceRoots"), cwd)
        {
            return Err(Error::ModeMismatch(method));
        }
        let sandbox = &result[sandbox_key];
        let reviewer = result["approvalsReviewer"].as_str();
        let policy = &result["approvalPolicy"];
        let sandbox_matches = self.matches_sandbox(sandbox, cwd);
        if policy == self.policy && sandbox_matches && self.matches_reviewer(reviewer) {
            return Ok(());
        }

        if let Some(mode) = MODES
            .into_iter()
            .take_while(|mode| Self::for_mode(*mode) != self)
            .find(|mode| Self::for_mode(*mode).matches_report(policy, sandbox, reviewer, cwd))
        {
            return Err(Error::RecoverMode(mode));
        }

        let refused_reviewer = self.reviewer == "auto_review"
            && reviewer == Some("user")
            && policy == self.policy
            && sandbox_matches;
        Err(if refused_reviewer {
            Error::ModeRefused(method)
        } else {
            Error::ModeMismatch(method)
        })
    }

    fn matches_report(
        self,
        policy: &Value,
        sandbox: &Value,
        reviewer: Option<&str>,
        cwd: &str,
    ) -> bool {
        policy == self.policy
            && self.matches_reviewer(reviewer)
            && self.matches_sandbox(sandbox, cwd)
    }

    fn matches_reviewer(self, reviewer: Option<&str>) -> bool {
        reviewer == Some(self.reviewer)
            || (self.reviewer == "auto_review" && reviewer == Some("guardian_subagent"))
    }

    fn matches_sandbox(self, reported: &Value, cwd: &str) -> bool {
        let mut expected = self.sandbox_policy(cwd);
        // Workspace write includes the working folder even with no extra roots.
        if matches!(self.sandbox, Sandbox::WorkspaceWrite)
            && reported["writableRoots"]
                .as_array()
                .is_some_and(|roots| roots.is_empty())
        {
            expected["writableRoots"] = json!([]);
        }
        *reported == expected
    }

    pub(super) fn thread_config(self) -> Value {
        let mut config = json!({ "features.goals": false });
        if matches!(self.sandbox, Sandbox::WorkspaceWrite) {
            config["sandbox_workspace_write"] = json!({
                "writable_roots": [],
                "network_access": false,
                "exclude_tmpdir_env_var": true,
                "exclude_slash_tmp": true,
            });
        }
        config
    }

    pub(super) fn sandbox_mode(self) -> &'static str {
        match self.sandbox {
            Sandbox::ReadOnly => "read-only",
            Sandbox::WorkspaceWrite => "workspace-write",
            Sandbox::FullAccess => "danger-full-access",
        }
    }

    pub(super) fn sandbox_policy(self, cwd: &str) -> Value {
        match self.sandbox {
            Sandbox::ReadOnly => json!({ "type": "readOnly", "networkAccess": false }),
            Sandbox::WorkspaceWrite => json!({
                "type": "workspaceWrite",
                "writableRoots": [cwd],
                "networkAccess": false,
                "excludeTmpdirEnvVar": true,
                "excludeSlashTmp": true,
            }),
            Sandbox::FullAccess => json!({ "type": "dangerFullAccess" }),
        }
    }
}

fn optional_workspace_roots(reported: Option<&Value>, cwd: &str) -> bool {
    reported.is_none_or(|roots| {
        roots
            .as_array()
            .is_some_and(|roots| roots.iter().all(|root| root == cwd))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_modes_set_every_codex_override() {
        use PermissionMode::*;
        for (mode, launch, turn, policy, reviewer) in [
            (ReadOnly, "read-only", "readOnly", "never", "user"),
            (
                Ask,
                "workspace-write",
                "workspaceWrite",
                "untrusted",
                "user",
            ),
            (
                AcceptEdits,
                "workspace-write",
                "workspaceWrite",
                "untrusted",
                "user",
            ),
            (
                AutoReview,
                "workspace-write",
                "workspaceWrite",
                "on-request",
                "auto_review",
            ),
            (
                FullAccess,
                "danger-full-access",
                "dangerFullAccess",
                "never",
                "user",
            ),
            (Unknown, "read-only", "readOnly", "never", "user"),
        ] {
            let settings = Settings::for_mode(mode);
            assert_eq!(settings.sandbox_mode(), launch);
            let sandbox = settings.sandbox_policy("/project");
            assert_eq!(sandbox["type"], turn);
            assert_eq!(settings.policy, policy);
            assert_eq!(settings.reviewer, reviewer);
            if turn == "workspaceWrite" {
                assert_eq!(sandbox["writableRoots"], json!(["/project"]));
                assert_eq!(sandbox["networkAccess"], false);
                assert_eq!(sandbox["excludeTmpdirEnvVar"], true);
                assert_eq!(sandbox["excludeSlashTmp"], true);
            }
        }
    }

    #[test]
    fn reported_settings_reject_each_wider_or_unknown_permission_field() {
        let settings = Settings::for_mode(PermissionMode::Ask);
        let reported = json!({
            "thread": {"id": "thread"},
            "cwd": "/project",
            "approvalPolicy": "untrusted",
            "approvalsReviewer": "user",
            "sandbox": {
                "type": "workspaceWrite",
                "writableRoots": ["/project"],
                "networkAccess": false,
                "excludeTmpdirEnvVar": true,
                "excludeSlashTmp": true
            }
        });
        assert!(
            settings
                .thread_id(&reported, "thread/start", "/project")
                .is_ok()
        );
        // An unknown false flag can still remove a restriction.
        for value in [json!(false), json!(true)] {
            let mut changed = reported.clone();
            changed["sandbox"]["futureRestriction"] = value;
            assert!(matches!(
                settings.thread_id(&changed, "thread/start", "/project"),
                Err(Error::ModeMismatch(_))
            ));
        }
        for (field, wider) in [
            ("/cwd", json!("/other")),
            ("/approvalPolicy", json!("never")),
            ("/approvalsReviewer", json!("auto_review")),
            ("/sandbox/writableRoots", json!(["/project", "/other"])),
            ("/sandbox/networkAccess", json!(true)),
            ("/sandbox/excludeTmpdirEnvVar", json!(false)),
            ("/sandbox/excludeSlashTmp", json!(false)),
        ] {
            let mut changed = reported.clone();
            *changed.pointer_mut(field).unwrap() = wider;
            assert!(
                matches!(
                    settings.thread_id(&changed, "thread/start", "/project"),
                    Err(Error::ModeMismatch(_))
                ),
                "{field}"
            );
        }
        for (field, wider) in [
            ("runtimeWorkspaceRoots", json!(["/other"])),
            (
                "activePermissionProfile",
                json!({"id": "custom", "extends": ":workspace"}),
            ),
        ] {
            let mut changed = reported.clone();
            changed[field] = wider;
            assert!(matches!(
                settings.thread_id(&changed, "thread/start", "/project"),
                Err(Error::ModeMismatch(_))
            ));
        }
    }
}
