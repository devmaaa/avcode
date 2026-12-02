//! A long message read in place, one bounded part at a time.
//!
//! The boundaries are found once, as the text arrives: each part ends at a
//! line break before it passes the display budget, and a part that starts
//! inside a code fence carries the fence's opening line, so every part draws
//! as the Markdown it is a piece of.

use std::ops::Range;

use super::source::{self, DISPLAY_BYTES, DISPLAY_LINES, Fence};

/// Bytes kept from just before the scanned end, to notice a text that was
/// replaced rather than extended.
const CHECK_BYTES: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Start {
    offset: usize,
    /// The opening line of the fence still open at `offset`.
    fence: Option<Range<usize>>,
}

/// The parts of one message. Pure data, kept between frames by the view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Parts {
    starts: Vec<Start>,
    /// Where scanning resumes: the start of the first line not yet counted.
    position: usize,
    /// How far the unfinished line at `position` is known to hold no line
    /// break, so each append is searched once.
    searched: usize,
    lines: usize,
    fence: Option<(Fence, Range<usize>)>,
    check: Vec<u8>,
    /// Bytes looked at for line breaks, for the tests that keep the scan
    /// proportional to what arrived.
    #[cfg(test)]
    examined: tests::Examined,
}

impl Default for Parts {
    fn default() -> Self {
        Self {
            starts: vec![Start {
                offset: 0,
                fence: None,
            }],
            position: 0,
            searched: 0,
            lines: 0,
            fence: None,
            check: Vec::new(),
            #[cfg(test)]
            examined: tests::Examined::default(),
        }
    }
}

/// One part ready to draw.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Part<'a> {
    pub(crate) index: usize,
    pub(crate) count: usize,
    /// The fence opening line to draw before `text`, when the part starts
    /// inside a fence.
    pub(crate) opening: &'a str,
    pub(crate) text: &'a str,
    /// Where `text` starts in the message.
    pub(crate) offset: usize,
}

impl Parts {
    /// Brings the boundaries up to date with `text`. Work is proportional to
    /// what arrived since the last call, unless the text was replaced.
    pub(crate) fn extend(&mut self, text: &str) {
        if !self.still_prefix_of(text) {
            *self = Self::default();
        }
        while self.step(text) {}
        let from = text.floor_char_boundary(self.position.saturating_sub(CHECK_BYTES));
        self.check = text.as_bytes()[from..self.position].to_vec();
    }

    fn still_prefix_of(&self, text: &str) -> bool {
        self.position <= text.len()
            && text.is_char_boundary(self.position)
            && text.as_bytes()[..self.position].ends_with(&self.check)
    }

    fn part_start(&self) -> usize {
        self.starts.last().map_or(0, |start| start.offset)
    }

    /// Counts one more line, or starts a new part before it. Returns false
    /// when only an unfinished line within the budget is left.
    fn step(&mut self, text: &str) -> bool {
        if self.position == text.len() {
            return false;
        }
        let start = self.part_start();
        // A line break past the part's budget changes nothing: the line
        // does not fit either way. Looking no further keeps a long line from
        // being searched again at every step.
        let limit = (start + DISPLAY_BYTES + 1).clamp(self.position, text.len());
        // What an earlier call already searched of this line holds no break.
        let from = self.searched.clamp(self.position, limit);
        let line_end = text.as_bytes()[from..limit]
            .iter()
            .position(|&byte| byte == b'\n')
            .map(|newline| from + newline + 1);
        #[cfg(test)]
        self.examined.add(line_end.unwrap_or(limit) - from);
        self.searched = line_end.map_or(limit, |_| self.position);
        let chart_body = self.fence.as_ref().is_some_and(|(fence, _)| fence.chart);
        let end = line_end.unwrap_or(limit);
        let first = self.position == start;
        if !first && (end - start > DISPLAY_BYTES || (!chart_body && self.lines == DISPLAY_LINES)) {
            self.begin(self.position);
            return true;
        }
        if end - start > DISPLAY_BYTES {
            // One line longer than a whole part: split it where the budget
            // ends.
            self.begin(text.floor_char_boundary(start + DISPLAY_BYTES));
            self.position = self.part_start();
            return true;
        }
        let Some(line_end) = line_end else {
            return false;
        };
        // The budget held the whole line, so a line break was found.
        let line = &text[self.position..line_end];
        let open = self.fence.as_ref().map(|(fence, _)| *fence);
        self.fence = match (open, source::fence_after(line, open)) {
            (None, Some(fence)) => Some((fence, self.position..line_end)),
            (_, None) => None,
            (Some(_), Some(_)) => self.fence.take(),
        };
        if !chart_body {
            self.lines += 1;
        }
        self.position = line_end;
        true
    }

    fn begin(&mut self, offset: usize) {
        self.starts.push(Start {
            offset,
            fence: self.fence.as_ref().map(|(_, line)| line.clone()),
        });
        self.lines = 0;
    }

    pub(crate) fn count(&self) -> usize {
        self.starts.len()
    }

    /// The part holding byte `offset` of the message.
    #[cfg(test)]
    pub(crate) fn holding(&self, offset: usize) -> usize {
        self.starts
            .partition_point(|start| start.offset <= offset)
            .saturating_sub(1)
    }

    /// Part `index` of `text`, the last one when `index` is past the end.
    /// Boundaries kept from another text never split a character: the part
    /// is cut at the character boundary before each.
    pub(crate) fn part<'a>(&self, text: &'a str, index: usize) -> Part<'a> {
        let index = index.min(self.starts.len().saturating_sub(1));
        let start = self.starts.get(index);
        let end = self
            .starts
            .get(index + 1)
            .map_or(text.len(), |next| next.offset);
        let end = text.floor_char_boundary(end);
        let offset = text.floor_char_boundary(start.map_or(0, |start| start.offset).min(end));
        Part {
            index,
            count: self.starts.len(),
            opening: start
                .and_then(|start| start.fence.as_ref())
                .and_then(|line| text.get(line.clone()))
                .unwrap_or(""),
            text: text.get(offset..end).unwrap_or_default(),
            offset,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A count beside the data: two scans of one text are equal however
    /// much each looked at. The bytes looked at in all, and the most any
    /// one step looked at.
    #[derive(Clone, Debug, Default, Eq)]
    pub(super) struct Examined(pub(super) usize, pub(super) usize);

    impl Examined {
        pub(super) fn add(&mut self, bytes: usize) {
            self.0 += bytes;
            self.1 = self.1.max(bytes);
        }
    }

    impl PartialEq for Examined {
        fn eq(&self, _: &Self) -> bool {
            true
        }
    }

    fn scanned(text: &str) -> Parts {
        let mut parts = Parts::default();
        parts.extend(text);
        parts
    }

    fn all<'a>(parts: &Parts, text: &'a str) -> Vec<Part<'a>> {
        (0..parts.count()).map(|i| parts.part(text, i)).collect()
    }

    #[test]
    fn parts_cover_the_message_once_within_the_budget() {
        let text = format!(
            "Start\n{}MIDDLE\n{}The end.\n",
            "a line of prose\n".repeat(400),
            "more prose here\n".repeat(400),
        );
        let parts = scanned(&text);
        assert!(parts.count() > 4);
        let joined: String = all(&parts, &text).iter().map(|part| part.text).collect();
        assert_eq!(joined, text);
        for part in all(&parts, &text) {
            assert!(part.text.len() <= DISPLAY_BYTES);
            assert!(part.text.lines().count() <= DISPLAY_LINES);
            assert!(part.text.ends_with('\n'));
        }
        let middle = text.find("MIDDLE").unwrap_or_default();
        let holding = parts.part(&text, parts.holding(middle));
        assert!(holding.text.contains("MIDDLE"));
        assert!(parts.part(&text, usize::MAX).text.ends_with("The end.\n"));
    }

    #[test]
    fn a_part_inside_a_fence_carries_its_opening_line() {
        let text = format!(
            "Before\n~~~~rust\n{}~~~~\nAfter\n",
            "let x = 1;\n".repeat(500)
        );
        let parts = scanned(&text);
        let parts = all(&parts, &text);
        assert_eq!(parts[0].opening, "");
        assert_eq!(parts[1].opening, "~~~~rust\n");
        assert_eq!(parts.last().map(|part| part.opening), Some("~~~~rust\n"));
        let after = format!("Before\n{}", "word ".repeat(DISPLAY_BYTES / 5 + 10));
        assert!(scanned(&after).part(&after, 1).opening.is_empty());
    }

    #[test]
    fn one_huge_line_splits_at_a_character_boundary() {
        let token = "界".repeat(DISPLAY_BYTES);
        let text = format!("{token}\nThe conclusion.\n");
        let parts = scanned(&text);
        let joined: String = all(&parts, &text).iter().map(|part| part.text).collect();
        assert_eq!(joined, text);
        assert!(
            parts
                .part(&text, usize::MAX)
                .text
                .ends_with("The conclusion.\n")
        );
    }

    #[test]
    fn streaming_in_chunks_finds_the_same_parts_and_a_replacement_rescans() {
        let text = format!("```\n{}```\nDone\n", "output line\n".repeat(900));
        let mut streamed = Parts::default();
        for end in (0..=text.len()).step_by(997).chain([text.len()]) {
            streamed.extend(&text[..end]);
        }
        assert_eq!(streamed.starts, scanned(&text).starts);
        let replaced = text.replacen("output", "OUTPUT", 1);
        streamed.extend(&replaced);
        assert_eq!(streamed, scanned(&replaced));
        streamed.extend("short");
        assert_eq!(streamed.count(), 1);
    }

    #[test]
    fn a_same_length_correction_across_a_boundary_never_splits_a_character() {
        // The corrected text keeps its length and the bytes before the
        // scanned end, so the kept boundary lands inside the new `é`.
        let text = format!("{}x\n", "a".repeat(2 * DISPLAY_BYTES));
        let parts = scanned(&text);
        let mut corrected = text.clone();
        corrected.replace_range(DISPLAY_BYTES - 1..DISPLAY_BYTES + 1, "é");
        assert_eq!(corrected.len(), text.len());
        let mut stale = parts.clone();
        stale.extend(&corrected);
        for parts in [&parts, &stale] {
            let joined: String = all(parts, &corrected)
                .iter()
                .map(|part| part.text)
                .collect();
            assert_eq!(joined, corrected);
        }
        let fresh = scanned(&corrected);
        let joined: String = all(&fresh, &corrected)
            .iter()
            .map(|part| part.text)
            .collect();
        assert_eq!(joined, corrected);
    }

    #[test]
    fn a_long_line_is_searched_only_within_the_part_budget() {
        // Each step looks at most one part ahead: a 4 MiB line without a
        // break is split into whole parts without rescanning its rest.
        let text = "b".repeat(4 * 1024 * 1024);
        let parts = scanned(&text);
        assert_eq!(parts.count(), text.len().div_ceil(DISPLAY_BYTES));
        let joined: String = all(&parts, &text).iter().map(|part| part.text).collect();
        assert_eq!(joined, text);
        // Every byte is looked at about once, never the rest of the line
        // at every part, and no step looks past one part's budget.
        assert!(
            parts.examined.0 <= text.len() + parts.count(),
            "examined {} of {}",
            parts.examined.0,
            text.len()
        );
        assert!(
            parts.examined.1 <= DISPLAY_BYTES + 1,
            "one step examined {}",
            parts.examined.1
        );
    }

    #[test]
    fn an_unfinished_line_is_searched_once_as_it_streams() {
        // A line without a break arrives a few bytes at a time until it
        // fills a part: each append is searched, not the whole line again.
        let text = "c".repeat(3 * DISPLAY_BYTES);
        let mut parts = Parts::default();
        for end in (0..=text.len()).step_by(7).chain([text.len()]) {
            parts.extend(&text[..end]);
        }
        assert_eq!(parts.starts, scanned(&text).starts);
        assert!(
            parts.examined.0 <= 2 * text.len(),
            "examined {} of {}",
            parts.examined.0,
            text.len()
        );
        let broken = format!("{}\nnext", &text[..100]);
        parts.extend(&broken);
        assert_eq!(parts, scanned(&broken));
    }

    #[test]
    fn chart_bodies_do_not_count_as_lines() {
        let chart = format!(
            "```chart\n{}```\n",
            "{\"v\":1}\n".repeat(DISPLAY_LINES + 20)
        );
        assert_eq!(scanned(&chart).count(), 1);
    }
}
