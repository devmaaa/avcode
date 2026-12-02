//! Fail-closed projection of diagnostic traffic onto local, bounded evidence.

use std::collections::HashMap;
use std::fs::File;
use std::io::Write as _;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use super::{DiagnosticError, Result};

const LIMIT: usize = 512 * 1024;
const TAIL: usize = 512;
const MAX_IDS: usize = 256;
const MAX_FIELDS: usize = 256;
const MAX_WIRE_BYTES: usize = crate::harness_process::MAX_TURN_BYTES;

pub(super) struct Wire {
    file: File,
    start: Instant,
    written: usize,
    raw_bytes: usize,
    aliases: HashMap<Value, usize>,
    full: bool,
}

impl Wire {
    pub(super) fn new(file: File) -> Result<Self> {
        let mut wire = Self {
            file,
            start: Instant::now(),
            written: 0,
            raw_bytes: 0,
            aliases: HashMap::new(),
            full: false,
        };
        let epoch_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|duration| duration.as_millis() as u64);
        wire.entry(json!({"event":"trace_start", "unix_ms":epoch_ms}))?;
        Ok(wire)
    }

    pub(super) fn frame(
        &mut self,
        direction: &'static str,
        len: usize,
        value: Option<&Value>,
    ) -> Result<()> {
        self.raw_bytes += len;
        if self.raw_bytes > MAX_WIRE_BYTES {
            self.entry(json!({"event":"wire_limit","direction":direction,"bytes":len}))?;
            return Err(DiagnosticError(
                "Codex exceeded the diagnostic wire byte limit.",
            ));
        }
        let frame = value.map(|value| {
            let mut fields = MAX_FIELDS;
            if let Some(raw_method) = value.get("method")
                && !known_method(raw_method)
            {
                return json!({
                    "id": value.get("id").map(|id| self.alias(id)),
                    "method": length(raw_method),
                    "payload": length(value)
                });
            }
            let mut projected = self.project(value, "", &mut fields);
            if value["method"] == "thread/tokenUsage/updated" {
                projected["usage"] = usage(&value["params"]["tokenUsage"]);
            }
            projected
        });
        self.entry(json!({"direction": direction, "bytes": len, "frame": frame}))
    }

    pub(super) fn entry(&mut self, mut entry: Value) -> Result<()> {
        if self.full {
            return Err(limit());
        }
        entry["elapsed_us"] = json!(self.start.elapsed().as_micros() as u64);
        let line = encode(&entry)?;
        if line.len() + 1 > LIMIT - TAIL - self.written {
            self.full = true;
            self.tail(json!({"event":"trace_limit"}))?;
            return Err(limit());
        }
        self.file.write_all(&line)?;
        self.file.write_all(b"\n")?;
        self.written += line.len() + 1;
        Ok(())
    }

    pub(super) fn tail(&mut self, mut entry: Value) -> Result<()> {
        entry["elapsed_us"] = json!(self.start.elapsed().as_micros() as u64);
        let line = encode(&entry)?;
        if line.len() + 1 > LIMIT - self.written {
            return Err(limit());
        }
        self.file.write_all(&line)?;
        self.file.write_all(b"\n")?;
        self.written += line.len() + 1;
        self.file.sync_all()?;
        Ok(())
    }

    fn project(&mut self, value: &Value, field: &str, remaining: &mut usize) -> Value {
        if *remaining == 0 {
            return length(value);
        }
        *remaining -= 1;
        match field {
            "id" | "threadId" | "turnId" | "rootTurnId" | "itemId" => return self.alias(value),
            "method" if known_method(value) => return value.clone(),
            "text"
            | "delta"
            | "message"
            | "cwd"
            | "model"
            | "userAgent"
            | "codexHome"
            | "runtimeWorkspaceRoots" => {
                return length(value);
            }
            _ => {}
        }
        match value {
            Value::Object(fields) => {
                let mut known = Map::new();
                let mut unknown = 0;
                for (key, value) in fields {
                    if *remaining > 0 && known_field(key) {
                        known.insert(key.clone(), self.project(value, key, remaining));
                    } else {
                        unknown += key.len() + bytes(value);
                    }
                }
                if unknown != 0 {
                    known.insert("unknown_bytes".into(), json!(unknown));
                }
                Value::Object(known)
            }
            Value::Array(items) if items.len() <= *remaining => {
                let mut projected = Vec::with_capacity(items.len());
                for item in items {
                    if *remaining == 0 {
                        return length(value);
                    }
                    projected.push(self.project(item, field, remaining));
                }
                Value::Array(projected)
            }
            Value::String(text) if safe_literal(field, text) => value.clone(),
            Value::Bool(_) if matches!(field, "networkAccess" | "includeHidden" | "ephemeral") => {
                value.clone()
            }
            Value::Null => Value::Null,
            _ => length(value),
        }
    }

    fn alias(&mut self, value: &Value) -> Value {
        if !value.is_i64()
            && !value.is_u64()
            && !value.as_str().is_some_and(|text| text.len() <= 512)
        {
            return length(value);
        }
        let index = self.aliases.len() + 1;
        if index <= MAX_IDS || self.aliases.contains_key(value) {
            json!({"alias": *self.aliases.entry(value.clone()).or_insert(index), "bytes": bytes(value), "string": value.is_string()})
        } else {
            length(value)
        }
    }
}

fn encode(entry: &Value) -> Result<Vec<u8>> {
    serde_json::to_vec(entry).map_err(|_| DiagnosticError("Diagnostic trace encoding failed."))
}

fn known_field(key: &str) -> bool {
    matches!(
        key,
        "id" | "method"
            | "params"
            | "result"
            | "error"
            | "code"
            | "message"
            | "clientInfo"
            | "name"
            | "title"
            | "version"
            | "capabilities"
            | "optOutNotificationMethods"
            | "userAgent"
            | "codexHome"
            | "threadSettings"
            | "modelProvider"
            | "serviceTier"
            | "instructionSources"
            | "thread"
            | "threadId"
            | "turn"
            | "turnId"
            | "rootTurnId"
            | "item"
            | "itemId"
            | "status"
            | "cwd"
            | "sandbox"
            | "sandboxPolicy"
            | "approvalPolicy"
            | "approvalsReviewer"
            | "networkAccess"
            | "activePermissionProfile"
            | "runtimeWorkspaceRoots"
            | "config"
            | "features.goals"
            | "ephemeral"
            | "includeHidden"
            | "data"
            | "nextCursor"
            | "supportedReasoningEfforts"
            | "reasoningEffort"
            | "effort"
            | "model"
            | "input"
            | "type"
            | "text"
            | "text_elements"
            | "delta"
    )
}

fn safe_literal(field: &str, text: &str) -> bool {
    match field {
        "modelProvider" => text == "openai",
        "optOutNotificationMethods" => text == "turn/diff/updated",
        "sandbox" => text == "read-only",
        "approvalPolicy" => text == "never",
        "approvalsReviewer" => text == "user",
        "type" => matches!(
            text,
            "readOnly" | "text" | "agentMessage" | "userMessage" | "reasoning"
        ),
        "status" => matches!(text, "inProgress" | "completed" | "failed" | "interrupted"),
        "reasoningEffort" | "effort" => matches!(
            text,
            "none" | "minimal" | "low" | "medium" | "high" | "xhigh"
        ),
        _ => false,
    }
}

fn known_method(value: &Value) -> bool {
    matches!(
        value.as_str(),
        Some(
            "initialize"
                | "initialized"
                | "model/list"
                | "thread/start"
                | "thread/started"
                | "turn/start"
                | "turn/started"
                | "turn/completed"
                | "thread/settings/updated"
                | "model/rerouted"
                | "item/started"
                | "item/completed"
                | "item/agentMessage/delta"
                | "error"
                | "thread/tokenUsage/updated"
                | "account/rateLimits/updated"
                | "item/commandExecution/requestApproval"
                | "item/fileChange/requestApproval"
                | "item/tool/requestUserInput"
                | "item/permissions/requestApproval"
                | "item/mcpToolCall/requestApproval"
        )
    )
}

fn usage(value: &Value) -> Value {
    let counters = |section: &Value| {
        let mut numbers = Map::new();
        for counter in [
            "inputTokens",
            "outputTokens",
            "cachedInputTokens",
            "reasoningOutputTokens",
            "totalTokens",
        ] {
            if let Some(number) = section[counter].as_u64() {
                numbers.insert(counter.into(), json!(number));
            }
        }
        Value::Object(numbers)
    };
    json!({
        "total": counters(&value["total"]),
        "last": counters(&value["last"]),
        "modelContextWindow": value["modelContextWindow"].as_u64(),
    })
}

fn bytes(value: &Value) -> usize {
    value
        .as_str()
        .map_or_else(|| value.to_string().len(), str::len)
}

fn length(value: &Value) -> Value {
    json!({"redacted_bytes": bytes(value)})
}

fn limit() -> DiagnosticError {
    DiagnosticError("The local diagnostic trace reached its size limit.")
}
