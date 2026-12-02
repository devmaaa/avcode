//! Antigravity's command input and output aliases inside ACP tool calls.

use avcode_events::{
    TerminalPatch, ToolCallContent, ToolCallUpdate, ToolKind, ToolOutputRetention, ToolStatus,
};
use serde_json::Value;

use crate::driver::tool_output::{OUTPUT_CAPPED, PATCH_BYTES, ProgressBudget};
use crate::event_delivery::serialized_size;

pub(super) const UNAVAILABLE: &str = "Terminal output is unavailable in avcode.";
const TAIL_BYTES: usize = 8 * 1024;

#[derive(Debug, Default)]
pub(super) struct Output {
    terminal: Option<Tail>,
    exit: Option<i64>,
    progress: ProgressBudget,
    preview: String,
    preview_offset: usize,
    recorded_bytes: usize,
}

pub(super) fn enrich(
    update: &mut ToolCallUpdate,
    value: &Value,
    earlier: ToolKind,
    previous: Option<&mut Output>,
    initial: bool,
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
        previous.apply(update, output, initial);
    }
}

pub(super) fn output_only(value: &Value) -> bool {
    value.as_object().is_some_and(|fields| {
        fields.keys().all(|key| {
            matches!(
                key.as_str(),
                "sessionUpdate" | "toolCallId" | "status" | "content" | "rawOutput"
            )
        })
    })
}

pub(super) fn command_line(input: &Value) -> Option<&str> {
    text(
        input,
        &["CommandLine", "commandLine", "command_line", "command"],
    )
}

impl Output {
    pub(super) fn retained(&self) -> Option<Vec<ToolCallContent>> {
        self.progress.capped().then(|| {
            self.terminal
                .iter()
                .flat_map(|terminal| terminal.items_with_head(self.exit))
                .collect()
        })
    }

    fn apply(&mut self, update: &mut ToolCallUpdate, raw: &Value, initial: bool) {
        let bytes = text(
            raw,
            &["combinedOutput", "combined_output", "formatted_output"],
        );
        let finished = update.status.is_some_and(ToolStatus::is_finished);
        let exit = raw["exitCode"]
            .as_i64()
            .or_else(|| raw["exit_code"].as_i64());
        self.exit = exit.or(self.exit);
        let inline = terminal_text(update.content.as_deref());
        if finished && inline.is_some() {
            annotate_exit(&mut update.content, self.exit);
            return;
        }
        let reported = inline.or(bytes).map(str::to_owned);
        if !finished && let Some(reported) = reported.as_deref() {
            update.raw_output = None;
            if !initial {
                self.increment(update, reported);
                return;
            }
            let snapshot = tail(reported);
            self.preview.clone_from(&snapshot.output);
            self.recorded_bytes = self.preview.len();
            self.preview_offset = snapshot.omitted_bytes as usize;
        }
        let content = &mut update.content;
        if finished && let Some(reported) = reported {
            let terminal = ToolCallContent::Terminal {
                output: reported,
                exit_code: self.exit,
            };
            let items = content.get_or_insert_with(Vec::new);
            remove_terminal(items);
            items.push(terminal);
        } else if finished && let Some(retained) = self.retained() {
            content.get_or_insert_with(Vec::new).extend(retained);
        } else if let Some(content) = content {
            self.apply_content(content, bytes);
        } else if bytes.is_some() || exit.is_some() {
            if let Some(bytes) = bytes {
                self.terminal = Some(tail(bytes));
            }
            *content = Some(self.terminal.iter().flat_map(Tail::content).collect());
        }
        annotate_exit(content, self.exit);
    }

    fn increment(&mut self, update: &mut ToolCallUpdate, reported: &str) {
        self.terminal = Some(tail(reported));
        if let Some(items) = &mut update.content {
            remove_terminal(items);
            if items.is_empty() {
                update.content = None;
            }
        }
        if self.progress.capped() {
            self.preserve_terminal(update);
            self.checkpoint(update);
            return;
        }
        let snapshot = reported.get(self.preview_offset..).unwrap_or(reported);
        let shared = self
            .preview
            .bytes()
            .zip(snapshot.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let keep = snapshot.floor_char_boundary(shared);
        let change = &snapshot[keep..];
        if change.is_empty() && keep == self.preview.len() {
            self.preserve_terminal(update);
            return;
        }
        let length = change.floor_char_boundary(change.len().min(PATCH_BYTES));
        update.terminal_patch = Some(Box::new(TerminalPatch {
            retain_bytes: keep,
            text: change[..length].into(),
        }));
        // Include the thread event tag around the already encoded update fields.
        if self.progress.charge(serialized_size(update) + 48) {
            self.recorded_bytes = keep + length;
            self.preview = snapshot.into();
        } else {
            update.terminal_patch = None;
            self.cap_preview(update);
            self.preserve_terminal(update);
            self.checkpoint(update);
            return;
        }
        if length < change.len() {
            self.cap_preview(update);
            self.checkpoint(update);
        }
    }

    fn checkpoint(&self, update: &mut ToolCallUpdate) {
        update.retention = self.retained().map(ToolOutputRetention::Terminal);
    }

    fn preserve_terminal(&self, update: &mut ToolCallUpdate) {
        if update.content.is_some() && self.recorded_bytes != 0 {
            update.terminal_patch = Some(Box::new(TerminalPatch {
                retain_bytes: self.recorded_bytes,
                text: String::new(),
            }));
        }
    }

    fn cap_preview(&mut self, update: &mut ToolCallUpdate) {
        self.progress.mark_capped();
        self.preview.clear();
        update.progress = Some(OUTPUT_CAPPED.into());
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

fn terminal_text(content: Option<&[ToolCallContent]>) -> Option<&str> {
    content?.iter().find_map(|item| match item {
        ToolCallContent::Terminal { output, .. } => Some(output.as_str()),
        _ => None,
    })
}

fn annotate_exit(content: &mut Option<Vec<ToolCallContent>>, exit: Option<i64>) {
    let (Some(content), Some(exit)) = (content, exit) else {
        return;
    };
    if let Some(ToolCallContent::Terminal { exit_code, .. }) = content
        .iter_mut()
        .rfind(|item| matches!(item, ToolCallContent::Terminal { .. }))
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

#[derive(Debug)]
struct Tail {
    output: String,
    head: String,
    omitted_bytes: u64,
}

impl Tail {
    fn content(&self) -> impl Iterator<Item = ToolCallContent> {
        self.items(None)
    }

    fn items_with_head(&self, exit_code: Option<i64>) -> impl Iterator<Item = ToolCallContent> {
        (!self.head.is_empty())
            .then(|| ToolCallContent::Terminal {
                output: self.head.clone(),
                exit_code: None,
            })
            .into_iter()
            .chain(terminal_items(
                &self.output,
                self.omitted_bytes - self.head.len() as u64,
                exit_code,
            ))
    }

    fn items(&self, exit_code: Option<i64>) -> impl Iterator<Item = ToolCallContent> {
        terminal_items(&self.output, self.omitted_bytes, exit_code)
    }
}

fn terminal_items(
    output: &str,
    omitted_bytes: u64,
    exit_code: Option<i64>,
) -> impl Iterator<Item = ToolCallContent> {
    (omitted_bytes > 0)
        .then_some(ToolCallContent::TerminalOmitted { omitted_bytes })
        .into_iter()
        .chain([ToolCallContent::Terminal {
            exit_code,
            output: output.into(),
        }])
}

fn remove_terminal(content: &mut Vec<ToolCallContent>) {
    content.retain(|item| {
        !matches!(
            item,
            ToolCallContent::Terminal { .. } | ToolCallContent::TerminalOmitted { .. }
        ) && !matches!(item, ToolCallContent::Text { text } if text == UNAVAILABLE)
    });
}

fn tail(output: &str) -> Tail {
    let start = output.ceil_char_boundary(output.len().saturating_sub(TAIL_BYTES));
    Tail {
        output: output[start..].to_owned(),
        head: output[..output.floor_char_boundary(start.min(TAIL_BYTES))].to_owned(),
        omitted_bytes: start as u64,
    }
}

fn text<'a>(value: &'a Value, fields: &[&str]) -> Option<&'a str> {
    fields.iter().find_map(|&field| value[field].as_str())
}
