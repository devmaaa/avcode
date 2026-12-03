//! Correlates admission and terminal evidence for one diagnostic turn.

use serde_json::{Value, json};

use crate::codex::protocol::{self, Message};
use crate::codex::settings::Settings;

use super::super::{DiagnosticError, OneTurn, Result};
use super::client::{Client, callback, early_eof, rpc_error, unexpected_work};

const TURN_REQUEST: u64 = 4;

pub(super) struct Thread<'a> {
    pub(super) id: String,
    pub(super) cwd: &'a str,
    pub(super) model: &'a str,
    pub(super) settings: Settings,
}

impl Thread<'_> {
    pub(super) fn settings_report(&self, params: &Value) -> Result<()> {
        if params["threadId"] != self.id {
            return Err(unexpected_work());
        }
        let report = &params["threadSettings"];
        if report["model"] != self.model
            || report["modelProvider"] != "openai"
            || !report["serviceTier"].is_null()
        {
            return Err(DiagnosticError::new(
                "Codex reported a different model, provider or service tier.",
            ));
        }
        self.settings
            .validate_report(report, "sandboxPolicy", "thread/settings/updated", self.cwd)
            .map_err(|_| {
                DiagnosticError::new(
                    "Codex reported different effective permissions during the diagnostic.",
                )
            })
    }
}

struct Observation<'a> {
    thread: &'a Thread<'a>,
    effort: &'a str,
    root: String,
    accepted: bool,
    terminal: Option<bool>,
    delta_bytes: usize,
    final_bytes: usize,
}

impl Client<'_> {
    pub(super) async fn turn(&mut self, thread: &Thread<'_>, turn: &OneTurn) -> Result<usize> {
        let root = uuid::Uuid::new_v4().to_string();
        let mut params =
            protocol::start_turn(&thread.id, &root, &turn.prompt, thread.cwd, thread.settings);
        params["model"] = json!(turn.model);
        params["effort"] = json!(turn.reasoning_level);
        let mut seen = Observation {
            thread,
            effort: &turn.reasoning_level,
            root,
            accepted: false,
            terminal: None,
            delta_bytes: 0,
            final_bytes: 0,
        };
        self.send(protocol::request(TURN_REQUEST, "turn/start", params))
            .await?;
        let mut closed = false;
        while let Some(message) = self.receive().await? {
            match message {
                Message::Response {
                    id: TURN_REQUEST,
                    result,
                } => {
                    let result = result.map_err(|error| rpc_error(&error))?;
                    if result["turn"]["id"] != seen.root || seen.accepted {
                        return Err(DiagnosticError::new(
                            "Codex returned a different or duplicate root turn ID.",
                        ));
                    }
                    self.files.mark_accepted()?;
                    self.wire.entry(json!({"event":"admission_confirmed"}))?;
                    seen.accepted = true;
                }
                Message::Notification { method, params } => seen.observe(&method, &params)?,
                Message::Request { .. } => return Err(callback()),
                _ => {}
            }
            if !closed && seen.accepted && seen.terminal.is_some() {
                self.close_input()?;
                closed = true;
            }
        }
        if !closed {
            return Err(early_eof());
        }
        let answer = seen.final_bytes.max(seen.delta_bytes);
        if seen.terminal == Some(true) && answer > 0 {
            Ok(answer)
        } else {
            Err(DiagnosticError::new(
                "The admitted Codex turn failed or returned no answer.",
            ))
        }
    }
}

impl Observation<'_> {
    fn observe(&mut self, method: &str, params: &Value) -> Result<()> {
        match method {
            "turn/started" | "turn/completed" => self.turn_notification(method, params),
            "thread/settings/updated" => {
                self.thread.settings_report(params)?;
                if params["threadSettings"]["effort"] != self.effort {
                    return Err(DiagnosticError::new(
                        "Codex reported a different reasoning level.",
                    ));
                }
                Ok(())
            }
            "thread/tokenUsage/updated" | "account/rateLimits/updated" => Ok(()),
            "error" => Err(rpc_error(params)),
            "model/rerouted" => Err(DiagnosticError::new(
                "Codex rerouted the diagnostic turn to a different model.",
            )),
            "item/agentMessage/delta" => {
                self.require_owned(params)?;
                self.delta_bytes += params["delta"].as_str().map_or(0, str::len);
                Ok(())
            }
            "item/started" | "item/completed" => self.item(method, params),
            method
                if method.starts_with("item/commandExecution/")
                    || method.starts_with("item/mcpToolCall/")
                    || method.starts_with("item/fileChange/") =>
            {
                Err(DiagnosticError::new(
                    "Codex reported a tool. The diagnostic stopped.",
                ))
            }
            _ => Ok(()), // Unknown notifications are already recorded as lengths.
        }
    }

    fn turn_notification(&mut self, method: &str, params: &Value) -> Result<()> {
        if params["threadId"] != self.thread.id || params["turn"]["id"] != self.root {
            return Err(unexpected_work());
        }
        if method == "turn/completed" {
            if self.terminal.is_some() {
                return Err(unexpected_work());
            }
            self.terminal = Some(params["turn"]["status"] == "completed");
        }
        Ok(())
    }

    fn item(&mut self, method: &str, params: &Value) -> Result<()> {
        self.require_owned(params)?;
        let item = &params["item"];
        match item["type"].as_str() {
            Some("agentMessage") if method == "item/completed" => {
                self.final_bytes += item["text"].as_str().map_or(0, str::len);
            }
            Some("agentMessage" | "userMessage" | "reasoning") => {}
            _ => {
                return Err(DiagnosticError::new(
                    "Codex reported a tool or unexpected item. The diagnostic stopped.",
                ));
            }
        }
        Ok(())
    }

    fn require_owned(&self, params: &Value) -> Result<()> {
        if params["threadId"] == self.thread.id && params["turnId"] == self.root {
            Ok(())
        } else {
            Err(unexpected_work())
        }
    }
}
