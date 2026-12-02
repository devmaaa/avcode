//! Which Unicode text can be drawn literally, and which text needs a mark.

use std::ops::Range;

use unicode_security::MixedScript as _;

use icu_normalizer::{ComposingNormalizerBorrowed, DecomposingNormalizerBorrowed};
use icu_properties::{
    CodePointMapData, PropertyNamesLong,
    props::{BidiClass, GeneralCategory, Script},
};
use unicode_segmentation::UnicodeSegmentation as _;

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

/// The characters the markers are made of. In source text they are
/// escaped too, so source can never spell a marker.
const MARKER_CHARACTERS: [char; 3] = ['\u{27e8}', '\u{27e9}', '\u{25cc}'];

pub(super) fn escaped(character: char) -> bool {
    if character.is_ascii() {
        return character.is_ascii_control() && character != '\n';
    }
    MARKER_CHARACTERS.contains(&character)
        || super::super::review::hidden_control(character)
        || matches!(
            category(character),
            GeneralCategory::Unassigned | GeneralCategory::PrivateUse
        )
        || character == '\u{fffd}'
}

/// An escape may split a grapheme, such as a stray joiner after a letter.
/// Marks stay with their base when the grapheme is drawable. Variation
/// selectors, joiners, tags and every other default-ignorable code point
/// are always markers: shaping would otherwise hide them.
pub(super) fn literal_prefix(cluster: &str) -> usize {
    cluster
        .char_indices()
        .find(|&(_, character)| escaped(character))
        .map_or(cluster.len(), |(at, _)| at)
}

/// Whether a cluster is not in normalisation form C: it would draw like a
/// different composition of the same letters, so it is spelled out.
pub(super) fn not_composed(cluster: &str) -> bool {
    !cluster.is_ascii() && !ComposingNormalizerBorrowed::new_nfc().is_normalized(cluster)
}

#[derive(Default)]
pub(crate) struct Notes {
    pub(crate) right_to_left: bool,
    pub(crate) marked_count: usize,
    marked: Vec<Range<usize>>,
    /// The scripts of the marked letters, in order of first appearance.
    scripts: Vec<Script>,
    /// Each marked digit, punctuation mark or symbol and the ASCII text it
    /// resembles, in order of first appearance.
    resembles: Vec<(char, String)>,
    /// Some cluster is not in normalisation form C and is spelled out.
    uncomposed: bool,
}

/// How many look-alike digits, punctuation marks and symbols the note names.
const NAMED_RESEMBLANCES: usize = 4;

impl Notes {
    /// Marks for any text a card shows for review or as an exact value.
    /// Every word whose letters all have ASCII look-alikes is marked, one
    /// letter or many, whatever stands beside it; so are letters of another
    /// script inside an ASCII word, and every digit, punctuation mark or
    /// symbol that resembles ASCII, wherever it stands.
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
                // Letters of more than one script in one token (Common,
                // Inherited and digits do not count) mark every letter that
                // has an ASCII look-alike, as an ASCII letter beside them does,
                // and every letter whose base under a diacritic has one.
                let mixed = !token
                    .chars()
                    .filter(|c| c.is_alphabetic())
                    .collect::<String>()
                    .as_str()
                    .is_single_script();
                let ascii_context = token.bytes().any(|byte| byte.is_ascii_alphanumeric())
                    || mixed
                    || token
                        .split(word_boundary)
                        .any(|word| reads_as_ascii(word, &mut confusable));
                let mut offset = start;
                for word in token.split_inclusive(word_boundary) {
                    if !word.is_ascii() {
                        notes.word(offset, word, (ascii_context, mixed), &mut confusable);
                    }
                    offset += word.len();
                }
            }
            start += part.len();
        }
        let mut looks = std::collections::HashMap::new();
        for (at, character) in text.char_indices() {
            if !character.is_ascii()
                && !character.is_alphabetic()
                && let Some(ascii) = looks
                    .entry(character)
                    .or_insert_with(|| ascii_look_alike(character))
                    .clone()
            {
                notes.add(at..at + character.len_utf8());
                if notes.resembles.iter().all(|(seen, _)| *seen != character) {
                    notes.resembles.push((character, ascii));
                }
            }
        }
        // A cluster that is not in form C is spelled out as code points
        // (`rows::Text`); every character of it is marked and the note
        // names it.
        for (at, cluster) in text.grapheme_indices(true) {
            if not_composed(cluster) {
                notes.uncomposed = true;
                for (offset, character) in cluster.char_indices() {
                    notes.add(at + offset..at + offset + character.len_utf8());
                }
            }
        }
        // One count per marked character, however many rules mark it.
        notes
            .marked
            .sort_unstable_by_key(|range| (range.start, range.end));
        notes.marked.dedup();
        notes.marked_count = notes.marked.len();
        notes.marked.dedup_by(|next, previous| {
            let joined = previous.end == next.start;
            if joined {
                previous.end = next.end;
            }
            joined
        });
        notes
    }

    fn word(
        &mut self,
        base: usize,
        word: &str,
        (ascii_context, mixed): (bool, bool),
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
            // Digits, punctuation and symbols have their own pass.
            if !ascii_context || !character.is_alphabetic() {
                continue;
            }
            let other_script = ascii_letter
                && !matches!(
                    scripts.get(character),
                    Script::Latin | Script::Common | Script::Inherited
                );
            if other_script
                || *confusable
                    .entry(character)
                    .or_insert_with(|| ascii_skeleton(character))
                || (mixed && base_look_alike(character))
            {
                self.add(base + at..base + at + character.len_utf8());
                let script = scripts.get(character);
                if !self.scripts.contains(&script) {
                    self.scripts.push(script);
                }
            }
        }
    }

    /// Ranges are sorted, counted and joined once all of them are known.
    fn add(&mut self, range: Range<usize>) {
        self.marked.push(range);
    }

    /// What the note under the review names: the script of each marked
    /// letter ("symbols" and "other Latin forms" for look-alikes that are
    /// not letters of another script), then what each marked digit,
    /// punctuation mark or symbol resembles.
    pub(crate) fn kinds(&self) -> impl Iterator<Item = String> + '_ {
        let scripts = self.scripts.iter().map(|&script| {
            match script {
                Script::Common | Script::Inherited => "symbols",
                Script::Latin => "other Latin forms",
                script => PropertyNamesLong::<Script>::new()
                    .get(script)
                    .unwrap_or("another script"),
            }
            .to_owned()
        });
        let named = self.resembles.iter().take(NAMED_RESEMBLANCES);
        let rest = self.resembles.len().saturating_sub(NAMED_RESEMBLANCES);
        scripts
            .chain(named.map(|(character, ascii)| {
                format!(
                    "“{character}” (U+{:04X}) looks like “{ascii}”",
                    u32::from(*character)
                )
            }))
            .chain((rest > 0).then(|| format!("{rest} more look-alike symbols")))
            .chain(
                self.uncomposed
                    .then(|| "letters not in composed form, shown as code points".to_owned()),
            )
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

/// A word with letters, every one of which has an ASCII look-alike, such
/// as `ѕһ` in Cyrillic. Real words of that script are marked too, because
/// they can stand for the ASCII word they resemble.
fn reads_as_ascii(word: &str, confusable: &mut std::collections::HashMap<char, bool>) -> bool {
    let mut letters = word.chars().filter(|c| c.is_alphabetic()).peekable();
    letters.peek().is_some()
        && letters.all(|c| *confusable.entry(c).or_insert_with(|| ascii_skeleton(c)))
}

/// A letter whose base, under its diacritics, is a non-ASCII look-alike of
/// an ASCII letter: Cyrillic `ӧ` over `о`. A Latin `ö` has an ASCII base.
fn base_look_alike(character: char) -> bool {
    let mut bytes = [0; 4];
    let decomposed =
        DecomposingNormalizerBorrowed::new_nfd().normalize(character.encode_utf8(&mut bytes));
    decomposed
        .chars()
        .next()
        .is_some_and(|base| base != character && !base.is_ascii() && ascii_skeleton(base))
}

fn ascii_skeleton(character: char) -> bool {
    ascii_look_alike(character).is_some()
}

/// The ASCII text a character resembles under the Unicode security
/// skeleton (UTS #39), if all of it is printable ASCII.
fn ascii_look_alike(character: char) -> Option<String> {
    let mut bytes = [0; 4];
    let skeleton: String = unicode_security::skeleton(character.encode_utf8(&mut bytes)).collect();
    (!skeleton.is_empty() && skeleton.bytes().all(|byte| byte.is_ascii_graphic()))
        .then_some(skeleton)
}
