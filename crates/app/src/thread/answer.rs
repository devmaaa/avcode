//! Fenced answers can span timeline rows without moving intervening tool calls.

use std::borrow::Cow;
use std::collections::HashMap;

use super::Item;

#[derive(Debug, Default)]
pub(crate) struct Answers {
    latest: Option<usize>,
    /// Boundaries before row indices, including the next row if the log ends
    /// at a boundary that does not draw a row.
    resets: Vec<usize>,
    contexts: HashMap<usize, Context>,
    continuations: HashMap<usize, Vec<usize>>,
    /// How many times the answers were reflowed, for the tests that keep
    /// a correction to one reflow per batch.
    #[cfg(test)]
    pub(crate) reflows: usize,
}

#[derive(Debug, PartialEq, Eq)]
struct Context {
    head: usize,
    fence: Fence,
    starts_midline: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Fence {
    opening: String,
    mark: u8,
    length: usize,
}

impl Answers {
    pub(super) fn record(&mut self, index: usize, items: &[Item]) {
        if let Some(previous) = self.latest.replace(index)
            && let Item::Message { text } = &items[previous]
            && let Some(fence) = open_after(text, self.contexts.get(&previous))
        {
            let head = self
                .contexts
                .get(&previous)
                .map_or(previous, |context| context.head);
            self.contexts.insert(
                index,
                Context {
                    head,
                    fence,
                    starts_midline: !text.ends_with('\n'),
                },
            );
            self.continuations.entry(head).or_default().push(index);
        }
    }

    pub(super) fn reset_at(&mut self, next: usize) {
        if !self.resets_at(next) {
            self.resets.push(next);
        }
        self.latest = None;
    }

    fn resets_at(&self, next: usize) -> bool {
        self.resets.last() == Some(&next)
    }

    /// Whether a boundary was recorded after row `index`.
    pub(super) fn resets_after(&self, index: usize) -> bool {
        self.resets.last().is_some_and(|&reset| reset > index)
    }

    pub(super) fn reflow(
        &mut self,
        items: &[Item],
        start: usize,
        mut changed: impl FnMut(usize, bool),
    ) {
        #[cfg(test)]
        {
            self.reflows += 1;
        }
        let mut from = start;
        let mut reset = self.resets.partition_point(|&reset| reset <= start);
        loop {
            self.latest = None;
            let until = self.resets.get(reset).copied().unwrap_or(items.len());
            self.reflow_scope(items, from..until, &mut changed);
            if until == items.len() {
                break;
            }
            from = until;
            reset += 1;
        }
        if self.resets_at(items.len()) {
            self.latest = None;
        }
    }

    fn reflow_scope(
        &mut self,
        items: &[Item],
        rows: std::ops::Range<usize>,
        changed: &mut impl FnMut(usize, bool),
    ) {
        let start = rows.start;
        let Some(scope) = items.get(rows) else {
            return;
        };
        for (offset, item) in scope.iter().enumerate() {
            let index = start + offset;
            match item {
                Item::Message { text } => {
                    self.continuations.remove(&index);
                    let previous = self.contexts.remove(&index);
                    let context_changed = if text.is_empty() {
                        false
                    } else {
                        self.record(index, items);
                        self.contexts.get(&index) != previous.as_ref()
                    };
                    changed(index, context_changed);
                }
                Item::WithdrawnMessage { .. } => {
                    self.contexts.remove(&index);
                    self.continuations.remove(&index);
                }
                _ => {}
            }
        }
    }

    /// The first row of the answer `index` continues, or `index` itself.
    fn head_of(&self, index: usize) -> usize {
        self.contexts
            .get(&index)
            .map_or(index, |context| context.head)
    }

    pub(super) fn correction_head(&self, index: usize, items: &[Item]) -> usize {
        if !matches!(items.get(index), Some(Item::Message { text }) if text.is_empty()) {
            return self.head_of(index);
        }
        // An empty segment carries no line state. If later revised or
        // withdrawn, start from the closest possible answer in its scope.
        let boundary = self.resets.partition_point(|&reset| reset <= index);
        let start = self.resets[..boundary].last().copied().unwrap_or(0);
        (start..index)
            .rev()
            .find(|&row| matches!(&items[row], Item::Message { text } if !text.is_empty()))
            .map_or(index, |row| self.head_of(row))
    }

    pub(crate) fn is_continuation(&self, index: usize) -> bool {
        self.contexts.contains_key(&index)
    }

    pub(crate) fn display_parts<'a>(&'a self, index: usize, text: &'a str) -> (&'a str, &'a str) {
        self.contexts.get(&index).map_or(("", text), |context| {
            let text = if context.starts_midline {
                text.strip_prefix("\r\n")
                    .or_else(|| text.strip_prefix('\n'))
                    .unwrap_or(text)
            } else {
                text
            };
            (&context.fence.opening, text)
        })
    }

    pub(crate) fn text<'a>(&self, index: usize, items: &'a [Item]) -> Option<Cow<'a, str>> {
        let head = self
            .contexts
            .get(&index)
            .map_or(index, |context| context.head);
        let Item::Message { text } = items.get(head)? else {
            return None;
        };
        let Some(parts) = self.continuations.get(&head) else {
            return Some(Cow::Borrowed(text));
        };
        let mut answer = text.clone();
        for &part in parts {
            if let Item::Message { text } = &items[part] {
                answer.push_str(text);
            }
        }
        Some(Cow::Owned(answer))
    }
}

fn open_after(text: &str, context: Option<&Context>) -> Option<Fence> {
    let mut open = context.map(|context| context.fence.clone());
    let mut lines = text.split_inclusive('\n');
    if context.is_some_and(|context| context.starts_midline) {
        // The first piece continues a line that started in the previous row.
        lines.next();
    }
    for line in lines {
        let body = line.trim_start_matches(' ');
        if line.len() - body.len() > 3 {
            continue;
        }
        let Some(&mark @ (b'`' | b'~')) = body.as_bytes().first() else {
            continue;
        };
        let length = body.bytes().take_while(|&byte| byte == mark).count();
        let tail = &body[length..];
        match &open {
            Some(fence)
                if fence.mark == mark && length >= fence.length && tail.trim().is_empty() =>
            {
                open = None;
            }
            None if length >= 3
                && body.trim_end().len() <= 256
                && (mark != b'`' || !tail.contains('`')) =>
            {
                open = Some(Fence {
                    opening: format!("{}\n", body.trim_end()),
                    mark,
                    length,
                });
            }
            _ => {}
        }
    }
    open
}
