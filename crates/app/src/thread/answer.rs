//! Fenced answers can span timeline rows without moving intervening tool calls.

use std::borrow::Cow;
use std::collections::HashMap;

use super::Item;

#[derive(Debug, Default)]
pub(crate) struct Answers {
    latest: Option<usize>,
    contexts: HashMap<usize, Context>,
    continuations: HashMap<usize, Vec<usize>>,
    /// How many times the answers were reflowed, for the tests that keep
    /// a correction to one reflow per batch.
    #[cfg(test)]
    pub(crate) reflows: usize,
}

#[derive(Debug)]
struct Context {
    head: usize,
    fence: Fence,
    starts_midline: bool,
}

#[derive(Clone, Debug)]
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

    pub(super) fn settle(&mut self) {
        self.latest = None;
    }

    pub(super) fn reflow(&mut self, items: &[Item], start: usize, changed: &mut Vec<usize>) {
        #[cfg(test)]
        {
            self.reflows += 1;
        }
        self.settle();
        for (index, item) in items.iter().enumerate().skip(start) {
            if matches!(item, Item::Message { .. }) {
                self.contexts.remove(&index);
                self.continuations.remove(&index);
            }
        }
        for (index, item) in items.iter().enumerate().skip(start) {
            if let Item::Message { text } = item {
                if !text.is_empty() {
                    self.record(index, items);
                }
                changed.push(index);
            }
        }
    }

    pub(crate) fn from_items(items: &[Item]) -> Self {
        let mut answers = Self::default();
        for (index, item) in items.iter().enumerate() {
            match item {
                Item::Message { .. } => answers.record(index, items),
                Item::User { .. }
                | Item::Engine { .. }
                | Item::TurnEnd { .. }
                | Item::HistoryNotice(_) => answers.settle(),
                _ => {}
            }
        }
        answers
    }

    /// The first row of the answer `index` continues, or `index` itself.
    pub(super) fn head_of(&self, index: usize) -> usize {
        self.contexts
            .get(&index)
            .map_or(index, |context| context.head)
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
