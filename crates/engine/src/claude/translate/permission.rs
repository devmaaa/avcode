//! Claude tool inputs are translated into the facts used by the engine policy.

use std::net::Ipv6Addr;

use avcode_events::ToolCallId;
use serde_json::Value;

use crate::driver::PermissionDetails;

use super::{
    Action, Notice, Permission, Translation, Translator, child_entry, inspect_fields, parent_tool,
    permission_contract, string, tools,
};

impl Translator {
    pub(super) fn harness_denial(&mut self, frame: &Value, out: &mut Translation) {
        let owner = parent_tool(frame)
            .map(|id| self.subagents.resolve(id))
            .or_else(|| self.subagents.task_owner(string(frame, "agent_id")?))
            .map(str::to_owned);
        if let Some(id) = owner {
            if let Some(event) = self
                .children
                .get_mut(&id)
                .and_then(|child| child.tools.harness_denial(frame))
            {
                out.events.push(child_entry(&id, event));
            }
        } else if frame["agent_id"].is_null() {
            out.events.extend(self.root.tools.harness_denial(frame));
        }
    }

    pub(super) fn permission(&mut self, frame: &Value, out: &mut Translation) {
        let Some(request_id) =
            string(frame, "request_id").filter(|id| crate::thread_log::bounded_harness_id(id))
        else {
            out.notices.push(Notice::MissingData("control request id"));
            return;
        };
        if !self.permission_requests.insert(request_id.to_owned()) {
            out.notices.push(Notice::RepeatedPermission);
            return;
        }
        let request = &frame["request"];
        if (!frame["parent_tool_use_id"].is_null() && parent_tool(frame).is_none())
            || string(request, "tool_use_id")
                .is_some_and(|id| !id.is_empty() && !crate::thread_log::bounded_harness_id(id))
        {
            out.action = Some(Action::UnsupportedControl(request_id.to_owned()));
            return;
        }
        inspect_fields(
            request,
            "control request",
            permission_contract::REQUEST_FIELDS,
            out,
        );
        if request["subtype"] == "can_use_tool" && request["tool_name"] == "AskUserQuestion" {
            self.question(frame, request_id, out);
            return;
        }
        out.action = match string(request, "subtype") {
            Some("can_use_tool") => self
                .permission_tool(frame, request_id, out)
                .map(Action::Permission),
            _ => {
                out.notices
                    .push(Notice::UnknownMessage("control request subtype"));
                None
            }
        }
        .or_else(|| Some(Action::UnsupportedControl(request_id.to_owned())));
    }

    fn question(&mut self, frame: &Value, request_id: &str, out: &mut Translation) {
        let request = &frame["request"];
        let subagent = self.permission_owner(frame).map(str::to_owned);
        let tools = if let Some(id) = &subagent {
            self.subagents.progress(id, out);
            &mut self.children.entry(id.clone()).or_default().tools
        } else {
            &mut self.root.tools
        };
        if let Some(tool) = string(request, "tool_use_id").filter(|id| !id.is_empty()) {
            tools.remember_question(ToolCallId::new(tool));
        }
        let offer = crate::claude::question::parse(request, subagent.clone());
        out.action = Some(Action::Question(crate::claude::question::Ask {
            request_id: request_id.to_owned(),
            offer,
            subagent,
        }));
    }

    fn permission_tool(
        &mut self,
        frame: &Value,
        request_id: &str,
        out: &mut Translation,
    ) -> Option<Permission> {
        let request = &frame["request"];
        let subagent = self.permission_owner(frame).map(str::to_owned);
        let tool_call = if let Some(id) = &subagent {
            self.subagents.progress(id, out);
            let mut activity = Translation::default();
            let result = self
                .children
                .entry(id.clone())
                .or_default()
                .tools
                .permission_tool(request, request_id, &mut activity);
            out.events.extend(
                activity
                    .events
                    .into_iter()
                    .map(|event| child_entry(id, event)),
            );
            out.notices.extend(activity.notices);
            result
        } else {
            self.root.tools.permission_tool(request, request_id, out)
        }?;
        let name = string(request, "tool_name").unwrap_or_default();
        let description = permission_contract::describe(request, name);
        if description.is_err() {
            out.notices
                .push(Notice::MissingData("complete permission input"));
        }
        Some(Permission {
            description,
            extra: crate::permission_contract::extras(
                request,
                permission_contract::REQUEST_FIELDS,
                true,
            ),
            request_id: request_id.to_owned(),
            tool_call,
            input: request["input"].clone(),
            name: name.to_owned(),
            subagent,
            additional_scope: !request["blocked_path"].is_null()
                || tools::permission_paths(request).next().is_some(),
        })
    }

    fn permission_owner<'a>(&'a self, frame: &'a Value) -> Option<&'a str> {
        let request = &frame["request"];
        parent_tool(frame)
            .map(|id| self.subagents.resolve(id))
            .or_else(|| self.subagents.task_owner(string(request, "agent_id")?))
            .or_else(|| {
                let tool = string(request, "tool_use_id").map(ToolCallId::new)?;
                let mut candidates = self
                    .children
                    .iter()
                    .filter(|(_, child)| child.tools.contains(&tool));
                let (id, _) = candidates.next()?;
                candidates.next().is_none().then_some(id.as_str())
            })
    }
}

impl Permission {
    pub(in crate::claude) fn undescribed(&self) -> bool {
        self.description.is_err()
    }

    pub(in crate::claude) fn extra_shape(&self) -> Option<String> {
        let fields = self.extra.as_object()?;
        (!fields.is_empty()).then(|| crate::permission_contract::shape(&self.extra))
    }

    fn has_extras(&self) -> bool {
        self.extra
            .as_object()
            .is_some_and(|fields| fields.values().any(|value| !value.is_null()))
    }

    pub(in crate::claude) fn avcode_tool(&self, server: Option<&str>) -> Option<&str> {
        if self.description.is_err()
            || self.additional_scope
            || self.subagent.is_some()
            || self.has_extras()
        {
            return None;
        }
        crate::tool_server::own_tool(server, &self.name)
    }

    pub(in crate::claude) fn details(&self) -> PermissionDetails {
        PermissionDetails {
            kind: tools::kind(&self.name),
            grant: self.grant_name(),
            subagent: self.subagent.clone(),
            target: self.target(),
            ..PermissionDetails::default()
        }
        .describe(&self.name, self.description)
        .review_extras(&self.extra)
    }

    fn target(&self) -> Option<avcode_events::PermissionTarget> {
        use crate::permission_target as target;
        match self.name.as_str() {
            "Bash" | "PowerShell" => target::command(string(&self.input, "command")?),
            "Read" | "Write" | "Edit" | "MultiEdit" => {
                target::path(string(&self.input, "file_path")?)
            }
            "Glob" | "Grep" => target::path(string(&self.input, "path")?),
            "WebFetch" => target::host(&fetch_host(string(&self.input, "url")?)?),
            _ => None,
        }
    }

    fn grant_name(&self) -> Option<String> {
        if self.additional_scope {
            return None;
        }
        match self.name.as_str() {
            "Bash" | "PowerShell"
                if self
                    .input
                    .get("dangerouslyDisableSandbox")
                    .is_none_or(|value| value.as_bool() == Some(false)) =>
            {
                string(&self.input, "command")
                    .filter(|command| !command.trim().is_empty() && command.len() <= 4096)
                    .map(|command| format!("{} {command}", self.name))
            }
            "WebFetch" => {
                fetch_host(string(&self.input, "url")?).map(|host| format!("WebFetch host:{host}"))
            }
            name if name
                .strip_prefix("mcp__")
                .and_then(|name| name.split_once("__"))
                .is_some_and(|(server, tool)| !server.is_empty() && !tool.is_empty()) =>
            {
                Some(name.to_owned())
            }
            _ => None,
        }
    }
}

// Only grant unambiguous HTTP(S) hosts. Unusual URL syntax can still be allowed once.
pub(super) fn fetch_host(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        || url
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte == b'\\')
    {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    if let Some(bracketed) = authority.strip_prefix('[') {
        let (address, port) = bracketed.split_once(']')?;
        check_port(port)?;
        return Some(format!("[{}]", address.parse::<Ipv6Addr>().ok()?));
    }
    let host_end = authority.find(':').unwrap_or(authority.len());
    let (host, port) = authority.split_at(host_end);
    check_port(port)?;
    let labels = host.strip_suffix('.').unwrap_or(host);
    if labels.len() > 253 || !labels.split('.').all(valid_label) {
        return None;
    }
    Some(host.to_ascii_lowercase())
}

fn check_port(port: &str) -> Option<()> {
    if !port.is_empty() {
        port.strip_prefix(':')?.parse::<u16>().ok()?;
    }
    Some(())
}

fn valid_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 63
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn grant(name: &str, input: Value) -> Option<String> {
        Permission {
            request_id: "request".into(),
            tool_call: ToolCallId::new("tool"),
            name: name.into(),
            input,
            subagent: None,
            additional_scope: false,
            description: Ok(()),
            extra: Value::Null,
        }
        .details()
        .grant
    }

    #[test]
    fn grants_cover_only_a_command_a_fetch_host_or_a_full_mcp_name() {
        for name in [
            "Read",
            "Edit",
            "Write",
            "Grep",
            "Glob",
            "WebSearch",
            "TodoWrite",
        ] {
            assert_eq!(
                grant(name, json!({"path": "/home/example/file"})),
                None,
                "{name}"
            );
        }
        assert_eq!(
            grant("Bash", json!({"command": "  printf done  "})).as_deref(),
            Some("Bash   printf done  ")
        );
        assert_eq!(grant("Bash", json!({"command": "x".repeat(4097)})), None);
        assert_eq!(
            grant(
                "Bash",
                json!({"command": "printf done", "dangerouslyDisableSandbox": true})
            ),
            None
        );
        assert_eq!(
            grant(
                "WebFetch",
                json!({"url": "HTTPS://Example.org:443/file?other=foo.example"})
            )
            .as_deref(),
            Some("WebFetch host:example.org")
        );
        assert_eq!(
            grant("WebFetch", json!({"url": "https://different.example/file"})).as_deref(),
            Some("WebFetch host:different.example")
        );
        for url in [
            "file:///example.org",
            "https://example.org@different.example",
            "https://example.org\\different.example",
            "https://example.org%2f.test",
        ] {
            assert_eq!(grant("WebFetch", json!({ "url": url })), None, "{url}");
        }
        assert_eq!(
            grant("mcp__weather__forecast", json!({})).as_deref(),
            Some("mcp__weather__forecast")
        );
        assert_eq!(grant("mcp__weather__", json!({})), None);
    }
}
