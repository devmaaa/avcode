//! Which Unicode text can be drawn literally, and which text needs a mark.

use std::ops::Range;

use icu_properties::{
    CodePointMapData, CodePointSetData, PropertyNamesLong,
    props::{BidiClass, ExtendedPictographic, GeneralCategory, Script, VariationSelector},
};

pub(super) const JOINER: char = '\u{200d}';

fn category(character: char) -> GeneralCategory {
    CodePointMapData::<GeneralCategory>::new().get(character)
}

pub(super) fn mark(character: char) -> bool {
    matches!(
        category(character),
        GeneralCategory::NonspacingMark
            | GeneralCategory::SpacingMark
            | GeneralCategory::EnclosingMark
    )
}

pub(super) fn escaped(character: char) -> bool {
    if character.is_ascii() {
        return character.is_ascii_control() && character != '\n';
    }
    super::super::review::hidden_control(character)
        || matches!(
            category(character),
            GeneralCategory::Unassigned | GeneralCategory::PrivateUse
        )
        || character == '\u{fffd}'
}

pub(super) fn variation(character: char) -> bool {
    CodePointSetData::new::<VariationSelector>().contains(character)
}

pub(super) fn joined_emoji(cluster: &str) -> bool {
    let pictographic = CodePointSetData::new::<ExtendedPictographic>();
    cluster.contains(JOINER)
        && cluster.split(JOINER).all(|part| {
            part.chars()
                .next()
                .is_some_and(|c| pictographic.contains(c))
        })
}

/// An escape may split a grapheme, such as a stray joiner after a letter.
/// Marks and selectors stay with their base when the grapheme is drawable.
pub(super) fn literal_prefix(cluster: &str) -> usize {
    let joined = joined_emoji(cluster);
    let mut base = false;
    for (at, character) in cluster.char_indices() {
        if escaped(character) {
            if (variation(character) && base) || (character == JOINER && joined) {
                continue;
            }
            return at;
        }
        base |= !mark(character) && character != ' ';
    }
    cluster.len()
}

#[derive(Default)]
pub(crate) struct Notes {
    pub(crate) right_to_left: bool,
    pub(crate) marked_count: usize,
    marked: Vec<Range<usize>>,
    /// The scripts of the marked characters, in order of first appearance.
    scripts: Vec<Script>,
}

impl Notes {
    /// Marks for text that will be executed or resolved: a command, its
    /// arguments, a path, a host, a folder, a tool name, or raw input whose
    /// meaning avcode does not know. Every word whose letters all have
    /// ASCII look-alikes is marked, whatever stands beside it. The app
    /// reaches it as `with_prose` with no prose ranges.
    #[cfg(test)]
    pub(crate) fn new(text: &str) -> Self {
        Self::with_prose(text, &[])
    }

    /// Marks for text whose `prose` ranges are known to be prose or file
    /// content and are never executed or used as a name: the old and new
    /// text of a file edit. Only there may a one-letter word inside running
    /// text of its own script stay unmarked.
    pub(crate) fn with_prose(text: &str, prose: &[Range<usize>]) -> Self {
        let mut notes = Self::default();
        if text.is_ascii() {
            return notes;
        }
        let mut confusable = std::collections::HashMap::new();
        let mut start = 0;
        for part in text.split_inclusive(token_boundary) {
            let token = part.trim_end_matches(token_boundary);
            if !token.is_ascii() {
                let ascii_context = token.bytes().any(|byte| byte.is_ascii_alphanumeric())
                    || reads_as_ascii_word(text, prose, start, token, &mut confusable);
                let mut offset = start;
                for word in token.split_inclusive(word_boundary) {
                    if !word.is_ascii() {
                        notes.word(offset, word, ascii_context, &mut confusable);
                    }
                    offset += word.len();
                }
            }
            start += part.len();
        }
        notes
    }

    fn word(
        &mut self,
        base: usize,
        word: &str,
        ascii_context: bool,
        confusable: &mut std::collections::HashMap<char, bool>,
    ) {
        let bidi = CodePointMapData::<BidiClass>::new();
        let scripts = CodePointMapData::<Script>::new();
        let ascii_letter = word.bytes().any(|byte| byte.is_ascii_alphabetic());
        for (at, character) in word.char_indices().filter(|(_, c)| !c.is_ascii()) {
            let right_to_left = matches!(
                bidi.get(character),
                BidiClass::RightToLeft | BidiClass::ArabicLetter
            );
            self.right_to_left |= right_to_left && character.is_alphabetic();
            if !ascii_context {
                continue;
            }
            let other_script = ascii_letter
                && character.is_alphabetic()
                && !matches!(
                    scripts.get(character),
                    Script::Latin | Script::Common | Script::Inherited
                );
            if other_script
                || *confusable
                    .entry(character)
                    .or_insert_with(|| ascii_skeleton(character))
            {
                self.add(base + at..base + at + character.len_utf8());
                let script = scripts.get(character);
                if !self.scripts.contains(&script) {
                    self.scripts.push(script);
                }
            }
        }
    }

    fn add(&mut self, range: Range<usize>) {
        self.marked_count += 1;
        if let Some(previous) = self.marked.last_mut()
            && previous.end == range.start
        {
            previous.end = range.end;
        } else {
            self.marked.push(range);
        }
    }

    /// Names for the note under the review: a script's own name, or
    /// "symbols" and "other Latin forms" for look-alikes that are not
    /// letters of another script.
    pub(crate) fn scripts(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.scripts.iter().map(|&script| match script {
            Script::Common | Script::Inherited => "symbols",
            Script::Latin => "other Latin forms",
            script => PropertyNamesLong::<Script>::new()
                .get(script)
                .unwrap_or("another script"),
        })
    }

    /// Whether a one-line preview must send the reader to the full review.
    pub(crate) fn needs_full_review(&self) -> bool {
        self.right_to_left || self.marked_count > 0
    }

    pub(crate) fn marks(&self, start: usize) -> impl Iterator<Item = &Range<usize>> {
        self.marked[self.marked.partition_point(|span| span.end <= start)..].iter()
    }
}

// Keep adjacent letters together even for scripts with no spaces between
// words. An ASCII suffix after a period is a separate word.
fn word_boundary(character: char) -> bool {
    !(character.is_alphanumeric() || character == '_' || mark(character))
}

fn token_boundary(character: char) -> bool {
    character.is_whitespace()
        || matches!(
            character,
            '\'' | '"' | '/' | '\\' | ';' | '|' | '&' | '(' | ')' | '<' | '>'
        )
        || escaped(character)
}

/// Whether a word of the token at `start` reads as ASCII, apart from a
/// one-letter word inside running text of its own script.
fn reads_as_ascii_word(
    text: &str,
    prose: &[Range<usize>],
    start: usize,
    token: &str,
    confusable: &mut std::collections::HashMap<char, bool>,
) -> bool {
    let mut at = start;
    for part in token.split_inclusive(word_boundary) {
        let word = part.trim_end_matches(word_boundary);
        let range = at..at + word.len();
        if reads_as_ascii(word, confusable) {
            // Only inside one prose range, and only with its own neighbours.
            // The ranges are sorted and do not overlap.
            let running = prose
                .get(prose.partition_point(|prose| prose.end < range.end))
                .filter(|prose| prose.start <= range.start)
                .is_some_and(|prose| {
                    in_running_text(
                        &text[prose.clone()],
                        range.start - prose.start..range.end - prose.start,
                        confusable,
                    )
                });
            if !running {
                return true;
            }
        }
        at += part.len();
    }
    false
}

/// A one-letter word such as Russian «с» in «поиск с кэшем», in prose. The word
/// right before it, separated by spaces only, belongs to the same script
/// and has a letter with no ASCII look-alike; after it comes a space, the
/// end of the text, or one sentence punctuation mark followed by a space or
/// the end. `| а поиск`, `а поиск` at the start, `поиск а.сом`, `поиск а/б`
/// and `rm -r а` stay marked.
fn in_running_text(
    text: &str,
    word: Range<usize>,
    confusable: &mut std::collections::HashMap<char, bool>,
) -> bool {
    let mut letters = text[word.clone()].chars();
    let Some(letter) = letters.next() else {
        return false;
    };
    if !letters.all(mark) {
        return false;
    }
    let (before, after) = (&text[..word.start], &text[word.end..]);
    let mut next = after.chars();
    let ends_like_a_word = match next.next() {
        None | Some(' ') => true,
        Some(
            '.' | ',' | '!' | '?' | ':' | ';' | '\'' | '"' | '\u{bb}' | '\u{201d}' | '\u{2019}'
            | ')' | ']' | '}',
        ) => matches!(next.next(), None | Some(' ')),
        Some(_) => false,
    };
    let Some(rest) = before.strip_suffix(' ') else {
        return false;
    };
    let rest = rest.trim_end_matches(' ');
    let from = rest
        .char_indices()
        .rev()
        .take_while(|&(_, c)| !word_boundary(c))
        .last()
        .map_or(rest.len(), |(at, _)| at);
    let script = CodePointMapData::<Script>::new().get(letter);
    ends_like_a_word && own_script_word(&rest[from..], script, confusable)
}

fn own_script_word(
    word: &str,
    script: Script,
    confusable: &mut std::collections::HashMap<char, bool>,
) -> bool {
    let scripts = CodePointMapData::<Script>::new();
    let mut own = false;
    for c in word.chars().filter(|c| c.is_alphabetic()) {
        if scripts.get(c) != script {
            return false;
        }
        own |= !*confusable.entry(c).or_insert_with(|| ascii_skeleton(c));
    }
    own
}

/// A word with letters, every one of which has an ASCII look-alike, such
/// as `ѕһ` in Cyrillic. Real words of that script are marked too, because
/// they can stand for the ASCII word they resemble.
fn reads_as_ascii(word: &str, confusable: &mut std::collections::HashMap<char, bool>) -> bool {
    let mut letters = word.chars().filter(|c| c.is_alphabetic()).peekable();
    letters.peek().is_some()
        && letters.all(|c| *confusable.entry(c).or_insert_with(|| ascii_skeleton(c)))
}

fn ascii_skeleton(character: char) -> bool {
    let mut bytes = [0; 4];
    let mut skeleton = unicode_security::skeleton(character.encode_utf8(&mut bytes)).peekable();
    skeleton.peek().is_some() && skeleton.all(|c| c.is_ascii_graphic())
}
