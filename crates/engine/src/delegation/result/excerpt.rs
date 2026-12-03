//! Keeps the ends of streamed answers and counts discarded UTF-8 bytes.

use serde_json::json;

pub(super) const EXCERPT_BYTES: usize = 2048;
const MARKER_END: &str = " bytes omitted] ";
const MAX_MARKER_BYTES: usize = " [".len() + 20 + MARKER_END.len();
const END_BYTES: usize = (EXCERPT_BYTES - MAX_MARKER_BYTES) / 2;

#[derive(Default, serde::Deserialize, serde::Serialize)]
pub(super) struct Excerpt {
    head: String,
    tail: String,
    bytes: usize,
}

impl Excerpt {
    pub(super) fn is_empty(&self) -> bool {
        self.bytes == 0
    }

    pub(super) fn push(&mut self, text: &str) {
        self.push_parts(text, text, text.len());
    }

    pub(super) fn append(&mut self, other: &Self) {
        let tail = if other.bytes > EXCERPT_BYTES {
            &other.tail
        } else {
            &other.head
        };
        self.push_parts(&other.head, tail, other.bytes);
    }

    fn push_parts(&mut self, head: &str, tail: &str, bytes: usize) {
        let total = self.bytes.saturating_add(bytes);
        if total > EXCERPT_BYTES {
            let previous = if self.bytes > EXCERPT_BYTES {
                &self.tail
            } else {
                &self.head
            };
            let tail = suffix(tail, END_BYTES);
            let mut joined = String::new();
            if bytes <= END_BYTES {
                joined.push_str(suffix(previous, END_BYTES - bytes));
            }
            joined.push_str(tail);
            self.tail = joined;
        }
        if self.bytes <= EXCERPT_BYTES {
            self.head.push_str(prefix(head, EXCERPT_BYTES - self.bytes));
        }
        self.bytes = total;
    }

    pub(super) fn finish(mut self) -> (String, bool) {
        if self.bytes <= EXCERPT_BYTES {
            return (self.head, false);
        }
        self.head.truncate(self.head.floor_char_boundary(END_BYTES));
        (with_marker(&self.head, &self.tail, self.bytes), true)
    }
}

pub(super) fn quote_to_fit(text: &str, truncated: bool, budget: usize) -> (String, usize) {
    let cost = quote_cost(text);
    if cost <= budget {
        return (text.to_owned(), cost);
    }
    let (head, tail, bytes) = stored_ends(text, truncated).unwrap_or((text, text, text.len()));
    let mut low = 0;
    let mut high = text.len().min(budget).saturating_add(1);
    let mut accepted = (String::new(), 0);
    while low < high {
        let middle = low + (high - low) / 2;
        let first = prefix(head, middle / 2);
        let last = suffix(tail, middle.div_ceil(2));
        let candidate = with_marker(first, last, bytes);
        let cost = quote_cost(&candidate);
        if cost <= budget {
            accepted = (candidate, cost);
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    accepted
}

fn quote_cost(text: &str) -> usize {
    json!(text).to_string().len() - 2
}

fn stored_ends(text: &str, truncated: bool) -> Option<(&str, &str, usize)> {
    if !truncated {
        return None;
    }
    // Older excerpts end in an ellipsis. A current marker starts at the
    // fixed head limit, rounded down to a UTF-8 boundary.
    (END_BYTES - 3..=END_BYTES).find_map(|marker| {
        let (head, rest) = text.split_at_checked(marker)?;
        let (omitted, tail) = rest.strip_prefix(" [")?.split_once(MARKER_END)?;
        if !(END_BYTES - 3..=END_BYTES).contains(&tail.len()) {
            return None;
        }
        let omitted: usize = omitted.parse().ok()?;
        let total = omitted.checked_add(head.len() + tail.len())?;
        (total > EXCERPT_BYTES).then_some((head, tail, total))
    })
}

fn with_marker(head: &str, tail: &str, bytes: usize) -> String {
    let omitted = bytes - head.len() - tail.len();
    format!("{head} [{omitted}{MARKER_END}{tail}")
}

pub(super) fn prefix(text: &str, bytes: usize) -> &str {
    &text[..text.floor_char_boundary(bytes)]
}

fn suffix(text: &str, bytes: usize) -> &str {
    &text[text.ceil_char_boundary(text.len().saturating_sub(bytes))..]
}
