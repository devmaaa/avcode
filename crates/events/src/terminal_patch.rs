//! A terminal patch keeps a prefix of the projected text and writes a new suffix.

use serde::{Deserialize, Serialize};

use crate::{ToolCall, ToolCallContent, ToolCallUpdate};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerminalPatch {
    pub retain_bytes: usize,
    pub text: String,
}

impl TerminalPatch {
    pub(crate) fn apply_content(call: &mut ToolCall, update: &ToolCallUpdate) {
        if let Some(content) = &update.content {
            if update.terminal_patch.is_some() {
                call.content.retain(|item| {
                    matches!(
                        item,
                        ToolCallContent::Terminal { .. } | ToolCallContent::TerminalOmitted { .. }
                    )
                });
                call.content.extend_from_slice(content);
            } else {
                call.content.clone_from(content);
            }
            call.payload.content_at = update.payload.content_at;
        }
        if let Some(patch) = &update.terminal_patch {
            patch.apply(&mut call.content);
        }
    }

    pub(crate) fn apply(&self, content: &mut Vec<ToolCallContent>) {
        if let Some(ToolCallContent::Terminal { output, .. }) = content
            .iter_mut()
            .rfind(|item| matches!(item, ToolCallContent::Terminal { .. }))
        {
            let keep = self.retain_bytes.min(output.len());
            output.truncate(output.floor_char_boundary(keep));
            output.push_str(&self.text);
        } else {
            if self.retain_bytes > 0 {
                content.push(ToolCallContent::TerminalOmitted {
                    omitted_bytes: self.retain_bytes as u64,
                });
            }
            content.push(ToolCallContent::Terminal {
                output: self.text.clone(),
                exit_code: None,
            });
        }
    }

    /// Combines successive patches buffered before a tool announcement.
    pub fn follow(&mut self, next: &Self) {
        if let Some(keep) = next.retain_bytes.checked_sub(self.retain_bytes)
            && self.text.is_char_boundary(keep)
        {
            self.text.truncate(keep);
            self.text.push_str(&next.text);
        } else {
            self.clone_from(next);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ToolCallId, ToolKind};

    #[test]
    fn legacy_terminal_snapshots_replay_as_replacements() {
        let legacy = r#"{"id":"tool","content":[{"type":"terminal","output":"legacy line","exit_code":null}]}"#;
        let update: ToolCallUpdate = serde_json::from_str(legacy).unwrap();
        assert!(update.terminal_patch.is_none());
        let mut call = ToolCall::new(ToolCallId::new("tool"), "Command", ToolKind::Execute);
        call.content.push(ToolCallContent::Terminal {
            exit_code: None,
            output: "previous".into(),
        });
        call.apply(&update);
        assert_eq!(
            call.content,
            [ToolCallContent::Terminal {
                exit_code: None,
                output: "legacy line".into()
            }]
        );
        assert!(
            serde_json::to_value(update)
                .unwrap()
                .get("terminal_patch")
                .is_none()
        );
    }
}
