//! Binds tool-server approval requests to their running calls, once per call.

use avcode_events::{PermissionIssue, ToolCallId};
use serde_json::{Value, json};

use crate::driver::PermissionDetails;
use crate::permission_contract::{conflict, optional, path};

use super::super::super::approval::mcp::{Request, arguments_digest};
use super::{Tools, identity};

pub(super) struct Call {
    server: Option<String>,
    tool: Option<String>,
    arguments: Option<[u8; 32]>,
    environment: Value,
}

impl Call {
    pub(super) fn from_item(item: &Value, raw_input: Option<&str>) -> Self {
        let name = |key| {
            identity(item, key)
                .filter(|_| path(&item[key]))
                .map(str::to_owned)
        };
        let arguments = raw_input
            .filter(|_| !conflict(item) && optional(&item["environmentId"], path))
            .map(arguments_digest);
        Self {
            server: name("server"),
            tool: name("tool"),
            arguments,
            environment: item["environmentId"].clone(),
        }
    }

    fn possible(&self, request: &Request) -> bool {
        request
            .server
            .as_ref()
            .is_none_or(|server| self.server.as_ref().is_none_or(|known| known == server))
            && request
                .tool
                .as_ref()
                .is_none_or(|tool| self.tool.as_ref().is_none_or(|known| known == tool))
    }

    fn verify(&self, request: &Request) -> Result<(), PermissionIssue> {
        let (Some(server), Some(tool), Some(arguments)) =
            (&self.server, &self.tool, &self.arguments)
        else {
            return Err(PermissionIssue::MissingToolCall);
        };
        if request
            .server
            .as_ref()
            .is_some_and(|expected| expected != server)
            || request
                .tool
                .as_ref()
                .is_some_and(|expected| expected != tool)
            || request
                .arguments
                .as_ref()
                .is_some_and(|expected| expected != arguments)
            || request
                .environment
                .as_ref()
                .is_some_and(|expected| expected != &self.environment)
        {
            return Err(PermissionIssue::Invalid);
        }
        Ok(())
    }

    fn details(&self) -> Option<PermissionDetails> {
        let name = json!([self.server.as_deref()?, self.tool.as_deref()?]).to_string();
        let mut details = PermissionDetails::default().describe(&name, Ok(()));
        if !self.environment.is_null() {
            details = details.review_note(&format!(
                "Tool registration environment:\n{}",
                self.environment
            ));
        }
        Some(details)
    }
}

impl Tools {
    /// A request with no candidate may wait for a start. A request with
    /// ambiguous or conflicting evidence is refuse-only.
    pub(in crate::codex::translate) fn matching_mcp(
        &self,
        request: &Request,
    ) -> Result<Option<ToolCallId>, PermissionIssue> {
        if let Some(item) = &request.item {
            if self.approved_mcp.contains(item) || self.settled.contains(item) {
                return Err(PermissionIssue::MissingToolCall);
            }
            if let Some(call) = self.mcp.get(item) {
                call.verify(request)?;
                return Ok(Some(item.clone()));
            }
            if self.started.contains(item) {
                return Err(PermissionIssue::MissingToolCall);
            }
            return Ok(None);
        }
        let mut candidates = self.mcp.iter().filter(|(id, call)| {
            self.active.contains_key(*id)
                && !self.approved_mcp.contains(*id)
                && call.possible(request)
        });
        let Some((id, call)) = candidates.next() else {
            return Ok(None);
        };
        if candidates.next().is_some() {
            return Err(PermissionIssue::MissingToolCall);
        }
        call.verify(request)?;
        Ok(Some(id.clone()))
    }

    pub(in crate::codex::translate) fn claim_mcp(&mut self, id: &ToolCallId) -> bool {
        self.approved_mcp.insert(id.clone())
    }

    pub(in crate::codex::translate) fn mcp_details(
        &self,
        id: &ToolCallId,
    ) -> Option<PermissionDetails> {
        self.mcp.get(id)?.details()
    }
}
