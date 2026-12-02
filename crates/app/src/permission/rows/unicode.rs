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
pub(super) fn literal_prefix(cluster: &str, spell: &Spell) -> usize {
    cluster
        .char_indices()
        .find(|&(_, character)| escaped(character) || spell.contains(&character))
        .map_or(cluster.len(), |(at, _)| at)
}

/// Marked code points spelled out at every occurrence.
pub(crate) type Spell = std::collections::BTreeSet<char>;

/// The marked code points a reader cannot tell apart where they are shown
/// together (one value, or the choices of one question): two or more
/// different ones that look like the same thing. A code point that is the
/// only one of its look-alike keeps its glyph, its underline and its note.
pub(crate) fn ambiguous<'a>(notes: impl IntoIterator<Item = &'a Notes>) -> Spell {
    let mut by_target: std::collections::HashMap<&str, Spell> = std::collections::HashMap::new();
    for notes in notes {
        for (character, target) in notes.look_alikes() {
            by_target.entry(target).or_default().insert(character);
        }
    }
    by_target
        .into_values()
        .filter(|group| group.len() > 1)
        .flatten()
        .collect()
}

/// Every marked code point among `notes`: what a resolved answer spells
/// out, since its row has no note of its own.
pub(crate) fn every_marked<'a>(notes: impl IntoIterator<Item = &'a Notes>) -> Spell {
    notes
        .into_iter()
        .flat_map(|notes| notes.look_alikes().map(|(character, _)| character))
        .collect()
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
    /// Each marked code point and what a reader takes it for (its
    /// look-alike target), in order of first appearance.
    looks: Vec<(char, String)>,
    /// Some cluster is not in normalisation form C and is spelled out.
    uncomposed: bool,
}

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
                // has an ASCII look-alike, as an ASCII letter beside them does.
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
                        notes.word(offset, word, ascii_context, &mut confusable);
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
                    .or_insert_with(|| target(character))
                    .clone()
            {
                notes.add(at..at + character.len_utf8());
                notes.looks_like(character, ascii);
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
            // Digits, punctuation and symbols have their own pass.
            if !character.is_alphabetic() {
                continue;
            }
            // Marked wherever it stands, whatever its context: a look-alike
            // that is not ordinary text in its own script, and one whose
            // plain counterpart is ASCII punctuation, which can stand beside
            // any script without a mark (`anywhere`).
            let styled = *confusable
                .entry(character)
                .or_insert_with(|| look_alike(character))
                && anywhere(character, scripts.get(character));
            if !ascii_context && !styled {
                continue;
            }
            let other_script = ascii_letter
                && !matches!(
                    scripts.get(character),
                    Script::Latin | Script::Common | Script::Inherited
                );
            if other_script
                || styled
                || *confusable
                    .entry(character)
                    .or_insert_with(|| look_alike(character))
            {
                self.add(base + at..base + at + character.len_utf8());
                let script = scripts.get(character);
                if !self.scripts.contains(&script) {
                    self.scripts.push(script);
                }
                let target = target(character).unwrap_or_else(|| character.to_string());
                self.looks_like(character, target);
            }
        }
    }

    /// Ranges are sorted, counted and joined once all of them are known.
    fn add(&mut self, range: Range<usize>) {
        self.marked.push(range);
    }

    fn looks_like(&mut self, character: char, target: String) {
        if self.looks.iter().all(|(seen, _)| *seen != character) {
            self.looks.push((character, target));
        }
    }

    /// Each marked code point with what a reader takes it for.
    pub(crate) fn look_alikes(&self) -> impl Iterator<Item = (char, &str)> {
        self.looks
            .iter()
            .map(|(character, target)| (*character, target.as_str()))
    }

    /// What the note under the review names: the script of each marked
    /// letter ("symbols" and "other Latin forms" for look-alikes that are
    /// not letters of another script), then every marked code point and
    /// what it looks like, so two values that differ only in which look-alike
    /// they use never have the same note.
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
        scripts
            .chain(self.looks.iter().map(|(character, target)| {
                format!(
                    "“{character}” (U+{:04X}) looks like “{target}”",
                    u32::from(*character)
                )
            }))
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
        && letters.all(|c| *confusable.entry(c).or_insert_with(|| look_alike(c)))
}

/// A look-alike letter marked wherever it stands: a styled letter
/// (mathematical, enclosed: script Common), one that UTS #39 restricts
/// from ordinary use (obsolete, compatibility or technical forms such as
/// `ᲃ` or fullwidth `ａ`), and one that looks like ASCII punctuation (`ノ`
/// for `/`), since the plain punctuation can stand beside any script.
fn anywhere(character: char, script: Script) -> bool {
    use unicode_security::GeneralSecurityProfile as _;
    matches!(script, Script::Common | Script::Inherited)
        || !character.identifier_allowed()
        || target(character).is_some_and(|target| {
            target.is_ascii() && !target.bytes().any(|byte| byte.is_ascii_alphanumeric())
        })
}

/// A letter that a reader can take for ASCII: it has an ASCII look-alike,
/// or its base under its accents does (Cyrillic `ӧ` over `о`). A Latin `ö`
/// sits on an ASCII base and is what it looks like.
fn look_alike(character: char) -> bool {
    ascii_skeleton(character) || base_look_alike(character)
}

/// What a reader takes a look-alike for: its ASCII look-alike, or for a
/// letter over a look-alike base, the same accents over the ASCII letter.
pub(crate) fn target(character: char) -> Option<String> {
    if let Some(ascii) = ascii_look_alike(character) {
        return Some(ascii);
    }
    base_look_alike(character).then(|| {
        let mut bytes = [0; 4];
        let skeleton: String =
            unicode_security::skeleton(character.encode_utf8(&mut bytes)).collect();
        ComposingNormalizerBorrowed::new_nfc()
            .normalize(&skeleton)
            .into_owned()
    })
}

/// A letter whose base, under its diacritics, is a non-ASCII look-alike of
/// an ASCII letter: Cyrillic `ӧ` over `о`. A Latin `ö` has an ASCII base.
fn base_look_alike(character: char) -> bool {
    let mut bytes = [0; 4];
    let decomposed =
        DecomposingNormalizerBorrowed::new_nfd().normalize(character.encode_utf8(&mut bytes));
    // Only accents count: a Hangul syllable also decomposes, into jamo.
    let mut parts = decomposed.chars();
    parts
        .next()
        .is_some_and(|base| base != character && !base.is_ascii() && ascii_skeleton(base))
        && parts.all(mark)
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
