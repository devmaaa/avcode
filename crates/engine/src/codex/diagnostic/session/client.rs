//! One wire writer with a default-deny method list and one model-start counter.

use std::path::Path;
use std::time::Instant;

use serde_json::{Value, json};
use tokio::io::AsyncWriteExt as _;
use tokio::process::{ChildStdin, ChildStdout};

use crate::codex::error::Failure;
use crate::codex::protocol::{self, Message};
use crate::harness_process::Lines;

use super::super::files::Files;
use super::super::wire::Wire;
use super::super::{DiagnosticError, Result};
use super::turn::Thread;

pub(super) enum Budget {
    Handshake,
    OneTurn { sent: u8 },
}

impl Budget {
    fn reserve(&mut self, method: &str) -> Result<bool> {
        match (self, method) {
            (_, "initialize" | "initialized") => Ok(false),
            (Self::OneTurn { .. }, "model/list" | "thread/start") => Ok(false),
            (Self::OneTurn { sent }, "turn/start") if *sent == 0 => {
                *sent += 1;
                Ok(true)
            }
            _ => Err(DiagnosticError::new(
                "The diagnostic wire budget refused this request.",
            )),
        }
    }
}

pub(super) struct Client<'a> {
    input: Option<ChildStdin>,
    output: Lines<ChildStdout>,
    pub(super) wire: &'a mut Wire,
    pub(super) files: &'a mut Files,
    budget: Budget,
    deadline: Instant,
    pub(super) opening_settings: Option<Value>,
}

impl<'a> Client<'a> {
    pub(super) fn new(
        input: ChildStdin,
        output: ChildStdout,
        wire: &'a mut Wire,
        files: &'a mut Files,
        budget: Budget,
        deadline: Instant,
    ) -> Self {
        Self {
            input: Some(input),
            output: Lines::new(output),
            wire,
            files,
            budget,
            deadline,
            opening_settings: None,
        }
    }

    pub(super) async fn send(&mut self, value: Value) -> Result<()> {
        let method = value["method"].as_str().ok_or(DiagnosticError::new(
            "Diagnostic writes need a permitted method.",
        ))?;
        let mut bytes = serde_json::to_vec(&value)
            .map_err(|_| DiagnosticError::new("Could not encode the diagnostic request."))?;
        bytes.push(b'\n');
        let start = self.budget.reserve(method)?;
        self.wire.frame("out_attempt", bytes.len(), Some(&value))?;
        if start {
            // Make uncertainty durable before any of the model-start frame can reach stdin.
            self.files.mark_uncertain()?;
        }
        if Instant::now() >= self.deadline {
            return Err(DiagnosticError::new(
                "The deadline elapsed before writing the request.",
            ));
        }
        self.input
            .as_mut()
            .ok_or(DiagnosticError::new("Diagnostic stdin is closed."))?
            .write_all(&bytes)
            .await?;
        self.wire
            .entry(json!({"event":"write_complete", "model_start":start}))
    }

    pub(super) async fn receive(&mut self) -> Result<Option<Message>> {
        loop {
            let Some(line) = self.output.next().await.map_err(|_| {
                DiagnosticError::new("Codex app-server output failed or exceeded the frame limit.")
            })?
            else {
                return Ok(None);
            };
            let value = serde_json::from_slice(&line).ok();
            self.wire.frame("in", line.len() + 1, value.as_ref())?;
            if let Some((message, _)) = Message::decode(&line) {
                return Ok(Some(message));
            }
            self.wire
                .entry(json!({"event":"ignored_malformed_frame"}))?;
        }
    }

    pub(super) async fn initialize(&mut self, profile: &Path, version: &str) -> Result<()> {
        let result = self.rpc(1, "initialize", protocol::initialize()).await?;
        let expected = format!("avcode/{version}");
        if result["userAgent"]
            .as_str()
            .and_then(|agent| agent.split_ascii_whitespace().next())
            != Some(expected.as_str())
        {
            return Err(DiagnosticError::new(format!(
                "Codex initialize did not echo {expected}, the identity for the verified release."
            )));
        }
        if result["codexHome"].as_str().map(Path::new) != Some(profile) {
            return Err(DiagnosticError::new(
                "Codex reported a different home from the prepared profile.",
            ));
        }
        self.wire
            .entry(json!({"event":"identity_verified", "client":"avcode", "version":version}))?;
        self.send(protocol::initialized()).await
    }

    pub(super) async fn rpc(
        &mut self,
        id: u64,
        method: &'static str,
        params: Value,
    ) -> Result<Value> {
        self.send(protocol::request(id, method, params)).await?;
        loop {
            match self.receive().await?.ok_or(early_eof())? {
                Message::Response { id: actual, result } if actual == id => {
                    return result.map_err(|error| rpc_error(&error));
                }
                Message::Notification {
                    method: notification,
                    params,
                } if method == "thread/start" && notification == "thread/settings/updated" => {
                    if self.opening_settings.replace(params).is_some() {
                        return Err(unexpected_work());
                    }
                }
                message => inspect_idle(message, None, method == "thread/start")?,
            }
        }
    }

    pub(super) async fn quiet(&mut self, thread: Option<&Thread<'_>>) -> Result<()> {
        let until = tokio::time::Instant::now() + super::QUIET;
        while let Ok(message) = tokio::time::timeout_at(until, self.receive()).await {
            inspect_idle(message?.ok_or(early_eof())?, thread, false)?;
        }
        Ok(())
    }

    pub(super) async fn close(&mut self, thread: Option<&Thread<'_>>) -> Result<()> {
        self.close_input()?;
        while let Some(message) = self.receive().await? {
            inspect_idle(message, thread, false)?;
        }
        Ok(())
    }

    pub(super) fn close_input(&mut self) -> Result<()> {
        self.input.take();
        self.wire.entry(json!({"event":"stdin_closed"}))
    }
}

fn inspect_idle(message: Message, thread: Option<&Thread<'_>>, opening: bool) -> Result<()> {
    match message {
        Message::Request { .. } => Err(callback()),
        Message::Notification { method, params } if method == "error" => Err(rpc_error(&params)),
        Message::Notification { method, params } if method == "thread/settings/updated" => {
            if let Some(thread) = thread {
                thread.settings_report(&params)
            } else {
                Err(unexpected_work())
            }
        }
        Message::Notification { method, .. }
            if matches!(
                method.as_str(),
                "turn/started"
                    | "turn/completed"
                    | "item/started"
                    | "item/completed"
                    | "item/agentMessage/delta"
            ) || (method == "thread/started" && !opening && thread.is_none()) =>
        {
            Err(unexpected_work())
        }
        _ => Ok(()),
    }
}

pub(super) fn early_eof() -> DiagnosticError {
    DiagnosticError::new("Codex closed stdout before the diagnostic exchange finished.")
}

pub(super) fn unexpected_work() -> DiagnosticError {
    DiagnosticError::new("Codex reported unexpected work or a different thread or turn.")
}

pub(super) fn callback() -> DiagnosticError {
    DiagnosticError::new(
        "Codex requested a server decision. The diagnostic stopped without authorizing it.",
    )
}

pub(super) fn rpc_error(error: &Value) -> DiagnosticError {
    match Failure::protocol(error) {
        Failure::SignedOut => super::signed_out(),
        Failure::Limit => DiagnosticError::new("Codex reported a usage limit."),
        _ => DiagnosticError::new("Codex rejected or failed a diagnostic request."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_write_gate_denies_every_unlisted_method_and_second_start() {
        let mut closed = Budget::Handshake;
        let mut one = Budget::OneTurn { sent: 0 };
        for method in [
            "turn/steer",
            "thread/goal/set",
            "thread/compact/start",
            "review/start",
            "account/login/start",
        ] {
            assert!(closed.reserve(method).is_err());
            assert!(one.reserve(method).is_err());
        }
        assert!(closed.reserve("turn/start").is_err());
        assert!(closed.reserve("thread/start").is_err());
        assert_eq!(one.reserve("turn/start").ok(), Some(true));
        assert!(one.reserve("turn/start").is_err());
    }
}
