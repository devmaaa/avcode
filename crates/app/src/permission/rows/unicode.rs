//! Which Unicode text can be drawn literally, and which text needs a mark.

use std::ops::Range;

use icu_properties::{
    CodePointMapData, CodePointSetData,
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
}

impl Notes {
    pub(crate) fn new(text: &str) -> Self {
        let mut notes = Self::default();
        if text.is_ascii() {
            return notes;
        }
        let mut confusable = std::collections::HashMap::new();
        let mut start = 0;
        for part in text.split_inclusive(token_boundary) {
            let token = part.trim_end_matches(token_boundary);
            if !token.is_ascii() {
                let ascii_context = token.bytes().any(|byte| byte.is_ascii_alphanumeric());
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

fn ascii_skeleton(character: char) -> bool {
    let mut bytes = [0; 4];
    let mut skeleton = unicode_security::skeleton(character.encode_utf8(&mut bytes)).peekable();
    skeleton.peek().is_some() && skeleton.all(|c| c.is_ascii_graphic())
}
