//! The stream's work is bounded only because a long reply is drawn one part
//! at a time: one stream given a block that never settles parses its whole
//! prefix on every update, which grows with the square of the block. These
//! checks stream generated mixed replies split exactly as the app splits
//! them (`Parts`), so raising the part limits fails here loudly.

use super::Stream;
use crate::markdown::parts::Parts;

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % n
    }
}

const PREFIXES: &[&str] = &["", "- ", "  ", "> ", "1. ", "   ", "    "];
const LINES: &[&str] = &[
    "plain words and *emphasis*",
    "```text",
    "~~~",
    "```",
    "| a | b |",
    "|---|---|",
    "| 1 | 2 |",
    "# Heading",
    "",
    "- item",
    "1. ordered",
    "> quoted",
    "<!-- comment **x** -->",
    "&amp; &copy;",
    "`code` and [link](https://example.test)",
    "---",
    "    indented code",
    "word word word word word word word word word word word word word word",
];

/// Random nesting of fences, tables, lists, quotes, comments and entities.
/// With long prose lines (`pad` words) a part reaches its byte limit before
/// its line limit; with none, its line limit first.
fn generated(seed: u64, size: usize) -> String {
    generated_with(seed, size, 24)
}

fn generated_with(seed: u64, size: usize, pad: usize) -> String {
    let mut rng = Rng(seed);
    let pad = " word".repeat(pad);
    let mut text = String::new();
    while text.len() < size {
        for _ in 0..rng.below(4) {
            text.push_str(PREFIXES[rng.below(PREFIXES.len())]);
        }
        let line = LINES[rng.below(LINES.len())];
        text.push_str(line);
        if !line.trim().is_empty() && !line.contains(['`', '~', '|']) {
            text.push_str(&pad);
        }
        text.push('\n');
    }
    text
}

/// Streams `text` in 48-byte steps as the app draws it: the newest part,
/// with the fence it starts inside of, through that part's own stream.
/// Returns the bytes parsed in all and the most one update parsed.
fn streamed_in_parts(text: &str) -> (usize, usize) {
    let mut parts = Parts::default();
    let mut stream = Stream::default();
    let mut shown_part = 0;
    let (mut parsed, mut worst) = (0, 0);
    for end in (48..text.len()).step_by(48).chain([text.len()]) {
        let end = text.ceil_char_boundary(end);
        let prefix = &text[..end];
        parts.extend(prefix);
        let part = parts.part(prefix, usize::MAX);
        if part.index != shown_part {
            shown_part = part.index;
            stream = Stream::default();
        }
        let update = stream.update(&format!("{}{}", part.opening, part.text));
        parsed += update.parsed;
        worst = worst.max(update.parsed);
    }
    (parsed, worst)
}

#[test]
fn a_long_mixed_reply_streamed_in_its_parts_keeps_bounded_work() {
    let mut failures = Vec::new();
    for seed in 1_u64..=4 {
        let text = generated(seed, 96 * 1024);
        let (parsed, worst) = streamed_in_parts(&text);
        // With parts of 160 lines or 24 KiB: 1.3–3.6 times the reply, and
        // at most 51 KB in one update. With 96 KiB parts: 19–61 times.
        if parsed > 5 * text.len() || worst > 64 * 1024 {
            failures.push(format!(
                "seed {seed}: {} bytes, parsed {parsed} ({:.2}x), worst update {worst}",
                text.len(),
                parsed as f64 / text.len() as f64
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The same mixed set with lines of about 500 bytes, so the byte limit
/// ends each part well before 160 lines.
#[test]
fn a_long_mixed_reply_of_long_lines_keeps_bounded_work() {
    let mut failures = Vec::new();
    for seed in 1_u64..=4 {
        let text = generated_with(seed, 192 * 1024, 96);
        let (parsed, worst) = streamed_in_parts(&text);
        // Now 1.9–2.5 times, at most 107 KB in one update (mend rounds
        // included). With a 96 KiB byte limit: 4.6–6.6 times, 158–211 KB.
        if parsed > 4 * text.len() || worst > 128 * 1024 {
            failures.push(format!(
                "seed {seed}: {} bytes, parsed {parsed} ({:.2}x), worst update {worst}",
                text.len(),
                parsed as f64 / text.len() as f64
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The same mixed set with short lines, so the line limit ends each part.
#[test]
fn a_long_mixed_reply_of_short_lines_keeps_bounded_work() {
    let mut failures = Vec::new();
    for seed in 1_u64..=4 {
        let text = generated_with(seed, 48 * 1024, 0);
        let (parsed, worst) = streamed_in_parts(&text);
        // Now 1.4–2.9 times, at most 8.6 KB in one update. With a 2,000
        // line limit: 5.9–11.2 times, 76–117 KB.
        if parsed > 5 * text.len() || worst > 16 * 1024 {
            failures.push(format!(
                "seed {seed}: {} bytes, parsed {parsed} ({:.2}x), worst update {worst}",
                text.len(),
                parsed as f64 / text.len() as f64
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Each limit on its own: the work checks above hold for these values.
/// Raising either lets one stream parse a whole unsettled block on every
/// update; measure both checks again before changing one.
#[test]
fn each_part_limit_is_pinned() {
    use crate::markdown::source::{DISPLAY_BYTES, DISPLAY_LINES};
    assert_eq!(DISPLAY_BYTES, 24 * 1024, "the byte limit of a part changed");
    assert_eq!(DISPLAY_LINES, 160, "the line limit of a part changed");
}
