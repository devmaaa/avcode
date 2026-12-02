//! Antigravity's command input and output aliases inside ACP tool calls.

use avcode_events::{ToolCallContent, ToolCallUpdate, ToolKind};
use serde_json::Value;

pub(super) const UNAVAILABLE: &str = "Terminal output is unavailable in avcode.";
const TAIL_BYTES: usize = 8 * 1024;

#[derive(Debug, Default)]
pub(super) struct Output {
    terminal: Option<Tail>,
    exit: Option<i64>,
}

pub(super) fn enrich(
    update: &mut ToolCallUpdate,
    value: &Value,
    earlier: ToolKind,
    previous: Option<&mut Output>,
) {
    let input = &value["rawInput"];
    let output = &value["rawOutput"];
    let command = command_line(input).or_else(|| text(output, &["commandLine", "command_line"]));
    let generic_title = update.title.as_deref() == Some("run_command");
    let kind = update.kind.unwrap_or(earlier);
    if kind != ToolKind::Execute
        && !(kind == ToolKind::Other && (generic_title || command.is_some()))
    {
        return;
    }
    // Display inference is independent of the tool kind used by permission policy.
    if update.kind.is_none() && earlier == ToolKind::Other {
        update.kind = Some(ToolKind::Execute);
    }
    if let Some(command) = command.filter(|command| !command.is_empty())
        && (generic_title || update.title.is_none())
    {
        update.title = Some(command.chars().take(1024).collect());
    }
    if let Some(previous) = previous {
        previous.apply(&mut update.content, output);
    }
}

pub(super) fn command_line(input: &Value) -> Option<&str> {
    text(
        input,
        &["CommandLine", "commandLine", "command_line", "command"],
    )
}

impl Output {
    fn apply(&mut self, content: &mut Option<Vec<ToolCallContent>>, raw: &Value) {
        let bytes = text(
            raw,
            &["combinedOutput", "combined_output", "formatted_output"],
        );
        let exit = raw["exitCode"]
            .as_i64()
            .or_else(|| raw["exit_code"].as_i64());
        self.exit = exit.or(self.exit);
        if let Some(content) = content {
            self.apply_content(content, bytes);
        } else if bytes.is_some() || exit.is_some() {
            if let Some(bytes) = bytes {
                self.terminal = Some(tail(bytes));
            }
            *content = Some(self.terminal.iter().flat_map(Tail::content).collect());
        }
        if let (Some(content), Some(exit)) = (content, self.exit) {
            if let Some(ToolCallContent::Terminal { exit_code, .. }) = content
                .iter_mut()
                .rev()
                .find(|item| matches!(item, ToolCallContent::Terminal { .. }))
            {
                *exit_code = Some(exit);
            } else {
                content.push(ToolCallContent::Terminal {
                    output: String::new(),
                    exit_code: Some(exit),
                });
            }
            content.push(ToolCallContent::Text {
                text: format!("Exit code: {exit}"),
            });
        }
    }

    fn apply_content(&mut self, content: &mut Vec<ToolCallContent>, bytes: Option<&str>) {
        self.terminal = None;
        let old = std::mem::take(content);
        for item in old {
            match item {
                ToolCallContent::Terminal { output, exit_code } => {
                    let tail = tail(&output);
                    content.extend(tail.items(exit_code));
                    self.terminal = Some(tail);
                }
                item => content.push(item),
            }
        }
        if self.terminal.is_none()
            && let Some(bytes) = bytes
        {
            let tail = tail(bytes);
            content.retain(
                |item| !matches!(item, ToolCallContent::Text { text } if text == UNAVAILABLE),
            );
            content.extend(tail.content());
            self.terminal = Some(tail);
        }
    }
}

#[derive(Debug)]
struct Tail {
    output: String,
    omitted_bytes: u64,
}

impl Tail {
    fn content(&self) -> impl Iterator<Item = ToolCallContent> {
        self.items(None)
    }

    fn items(&self, exit_code: Option<i64>) -> impl Iterator<Item = ToolCallContent> {
        (self.omitted_bytes != 0)
            .then_some(ToolCallContent::TerminalOmitted {
                omitted_bytes: self.omitted_bytes,
            })
            .into_iter()
            .chain([ToolCallContent::Terminal {
                exit_code,
                output: self.output.clone(),
            }])
    }
}

fn tail(output: &str) -> Tail {
    let start = output.ceil_char_boundary(output.len().saturating_sub(TAIL_BYTES));
    Tail {
        output: output[start..].to_owned(),
        omitted_bytes: start as u64,
    }
}

fn text<'a>(value: &'a Value, fields: &[&str]) -> Option<&'a str> {
    fields.iter().find_map(|&field| value[field].as_str())
}
