//! Records the action and scope that a Codex permission review displays.

use std::path::Path;

use avcode_events::{
    PermissionTarget, ThreadEvent, ToolCall, ToolCallContent, ToolCallId, ToolCallUpdate, ToolKind,
    ToolStatus,
};
use serde_json::{Value, json};

use crate::driver::PermissionDetails;
use crate::driver::tool_output::EditProgress;
use crate::permission_target as target;

use super::super::super::approval::{Kind, contract};
use super::{Tools, Translation, identity, presentation, update};

const MAX_GRANT_COMMAND_BYTES: usize = 4096;

impl Tools {
    pub(in crate::codex::translate) fn approval(
        &mut self,
        id: &ToolCallId,
        params: &Value,
        kind: &Kind,
        inherited: bool,
    ) -> (Translation, PermissionDetails) {
        let mut result = Translation::default();
        let details = match kind {
            Kind::Command(_) => self
                .command_approval(id, params, inherited, &mut result)
                .describe("commandExecution", contract::command(params)),
            Kind::FileChange => {
                self.ensure(id, "Edit files", ToolKind::Edit, &mut result);
                let details = self.file_approval(id, params);
                result.events.extend(
                    self.edit_progress
                        .get_mut(id)
                        .and_then(EditProgress::take)
                        .map(ThreadEvent::ToolCallUpdate),
                );
                details
            }
            Kind::AdditionalPermissions(profile) => {
                self.ensure(
                    id,
                    "Request additional permissions",
                    ToolKind::Other,
                    &mut result,
                );
                let mut content = presentation::permission_scope(params);
                content.push(ToolCallContent::Text {
                    text: "Requested permission profile · for the rest of this turn.".into(),
                });
                let mut update = ToolCallUpdate::new(id.clone()).content(content);
                update.raw_input = presentation::approval_input(params);
                result.events.push(ThreadEvent::ToolCallUpdate(update));
                PermissionDetails::default().describe(
                    "requestPermissions",
                    profile.as_ref().map(|_| ()).map_err(|reason| *reason),
                )
            }
            Kind::McpElicitation | Kind::McpQuestion(_) => {
                let title = identity(&params["_meta"], "tool_name").unwrap_or("MCP tool");
                self.ensure(id, title, ToolKind::Other, &mut result);
                let name = contract::mcp_name(params).unwrap_or_default();
                let known = matches!(kind, Kind::McpElicitation)
                    && self.mcp.get(id).and_then(Option::as_deref) == Some(name.as_str())
                    && !name.is_empty()
                    && !crate::permission_contract::conflict(params);
                let description = known
                    .then_some(())
                    .ok_or("missing or conflicting Codex MCP tool identity or arguments");
                PermissionDetails::default().describe(&name, description)
            }
        };
        (result, details)
    }

    fn file_approval(&self, id: &ToolCallId, params: &Value) -> PermissionDetails {
        let paths = self.pending_edits.get(id);
        let grant = params["grantRoot"].as_str().and_then(target::path);
        let description = contract::file(params, paths.is_some());
        let mut details = PermissionDetails {
            kind: ToolKind::Edit,
            paths: if params["grantRoot"].is_null() {
                paths.cloned().unwrap_or_default()
            } else {
                Vec::new()
            },
            engine_decides: true,
            target: grant.or_else(|| target::diff(id)),
            ..PermissionDetails::default()
        }
        .describe("fileChange", description);
        if !params["grantRoot"].is_null()
            && let Some(PermissionTarget::Review { scope, .. }) = &mut details.target
        {
            *scope = Some("Requested write root · for the rest of this session".into());
        }
        details
    }

    fn command_approval(
        &mut self,
        id: &ToolCallId,
        params: &Value,
        inherited: bool,
        result: &mut Translation,
    ) -> PermissionDetails {
        if self.settled.contains(id) {
            self.restart(id);
            self.started.remove(id);
        }
        let command = params["command"].as_str();
        let host = params["networkApprovalContext"]["host"].as_str();
        let network_only = presentation::managed_network_host(params);
        let title = command.map_or_else(
            || {
                network_only.map_or_else(
                    || "Run command".into(),
                    |host| format!("Network access to {host}"),
                )
            },
            presentation::bounded,
        );
        let mut call = ToolCall::new(id.clone(), title, ToolKind::Execute);
        call.raw_input = presentation::approval_input(params);
        let scoped = presentation::command_has_scope(params);
        if inherited {
            call.content.push(ToolCallContent::Text {
                text: "Working folder inherited from this turn (cwd below).".into(),
            });
        }
        if scoped {
            if let Some(host) = host.filter(|_| network_only.is_none()) {
                call.title = format!(
                    "{} · network access to {}",
                    call.title,
                    presentation::bounded(host)
                );
            }
            call.status = ToolStatus::Completed;
            call.content.extend(presentation::permission_scope(params));
        } else {
            self.track_open(id);
        }
        if self.announced.insert(id.clone()) {
            result.events.push(ThreadEvent::ToolCall(call));
        } else {
            let mut update = update(call);
            if !scoped {
                update.status = None;
            }
            result.events.push(ThreadEvent::ToolCallUpdate(update));
        }
        PermissionDetails {
            kind: ToolKind::Execute,
            grant: command_grant(params),
            target: if let Some(host) = host {
                target::host(host)
            } else {
                // Only a plain command is what its command line says. Older
                // servers send no kind.
                command
                    .filter(|_| params["kind"].is_null() || params["kind"] == "command")
                    .and_then(target::command)
            },
            ..PermissionDetails::default()
        }
    }
}

fn command_grant(params: &Value) -> Option<String> {
    if !(params["kind"].is_null() || params["kind"] == "command")
        || !(params["environmentId"].is_null() || params["environmentId"] == "local")
        || params["availableDecisions"] != json!(["accept", "cancel"])
        || [
            "networkApprovalContext",
            "approvalId",
            "reason",
            "additionalPermissions",
            "proposedExecpolicyAmendment",
            "proposedNetworkPolicyAmendments",
        ]
        .iter()
        .any(|key| !params[*key].is_null())
    {
        return None;
    }
    let command = params["command"].as_str()?;
    let cwd = params["cwd"].as_str()?;
    if command.len() > MAX_GRANT_COMMAND_BYTES
        || cwd.len() > MAX_GRANT_COMMAND_BYTES
        || !Path::new(cwd).is_absolute()
    {
        return None;
    }
    Some(json!(["codex-command", cwd, command]).to_string())
}
