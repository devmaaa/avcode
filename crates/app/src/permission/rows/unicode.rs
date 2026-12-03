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

/// What is spelled out inline, at every occurrence: code points, and whole
/// clusters (a decomposed letter beside its composed form).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Spell {
    chars: std::collections::BTreeSet<char>,
    clusters: std::collections::BTreeSet<String>,
}

impl Spell {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn contains(&self, character: &char) -> bool {
        self.chars.contains(character)
    }

    pub(crate) fn spells_cluster(&self, cluster: &str) -> bool {
        self.clusters.contains(cluster)
    }

    pub(crate) fn union(mut self, other: &Self) -> Self {
        self.chars.extend(other.chars.iter().copied());
        self.clusters.extend(other.clusters.iter().cloned());
        self
    }
}

impl Extend<char> for Spell {
    fn extend<I: IntoIterator<Item = char>>(&mut self, characters: I) {
        self.chars.extend(characters);
    }
}

/// Common typographic punctuation whose members look different from one
/// another although they share a look-alike target: the paired curly
/// quotes, guillemets, the en dash and the ellipsis. They keep glyph,
/// underline and note; they never force each other to be spelled.
pub(crate) const DISTINCT_BY_EYE: [char; 10] = [
    '\u{201c}', '\u{201d}', '\u{2018}', '\u{2019}', '\u{ab}', '\u{bb}', '\u{2039}', '\u{203a}',
    '\u{2013}', '\u{2026}',
];

/// What a reader cannot tell apart where it is shown together (one review,
/// one value, or the choices of one question): two or more different marked
/// code points that look like the same thing (those of `DISTINCT_BY_EYE`
/// excepted), and a decomposed letter beside its composed form or another
/// spelling of it. Anything alone of its kind keeps its glyph, its underline
/// and its note.
pub(crate) fn ambiguous<'a>(notes: impl IntoIterator<Item = &'a Notes>) -> Spell {
    use std::collections::{BTreeSet, HashMap};
    let mut by_target: HashMap<&str, BTreeSet<char>> = HashMap::new();
    let mut by_letter: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    for notes in notes {
        for (character, target) in notes.look_alikes() {
            by_target.entry(target).or_default().insert(character);
        }
        for (cluster, reading) in &notes.forms {
            by_letter.entry(reading).or_default().insert(cluster);
        }
        for (composed, reading) in &notes.composed {
            by_letter.entry(reading).or_default().insert(composed);
        }
        for (cluster, reading) in &notes.likes {
            by_letter.entry(reading).or_default().insert(cluster);
        }
    }
    let mut spell = Spell::new();
    for group in by_target.into_values().filter(|group| group.len() > 1) {
        spell.extend(group.into_iter().filter(|c| !DISTINCT_BY_EYE.contains(c)));
    }
    // Clusters that read alike (a decomposed letter and its composed form,
    // two decomposed letters, a look-alike under an accent beside the letter
    // it resembles): all but a plain composed letter are spelled.
    for forms in by_letter.into_values().filter(|forms| forms.len() > 1) {
        spell.clusters.extend(
            forms
                .into_iter()
                .filter(|form| not_composed(form) || form.chars().any(look_alike))
                .map(str::to_owned),
        );
    }
    spell
}

/// What a resolved answer spells out, since its row has no note of its
/// own: every marked code point (those of `DISTINCT_BY_EYE` keep their
/// glyph and underline) and every decomposed letter.
pub(crate) fn every_marked<'a>(notes: impl IntoIterator<Item = &'a Notes>) -> Spell {
    let mut spell = Spell::new();
    for notes in notes {
        spell.extend(
            notes
                .look_alikes()
                .map(|(character, _)| character)
                .filter(|c| !DISTINCT_BY_EYE.contains(c)),
        );
        spell
            .clusters
            .extend(notes.forms.iter().map(|(cluster, _)| cluster.clone()));
    }
    spell
}

/// Whether a cluster is not in normalisation form C: a decomposed letter
/// (or another equivalent spelling) that draws like its composed form.
pub(super) fn not_composed(cluster: &str) -> bool {
    !cluster.is_ascii() && !ComposingNormalizerBorrowed::new_nfc().is_normalized(cluster)
}

#[derive(Default)]
pub(crate) struct Notes {
    pub(crate) right_to_left: bool,
    /// Every marked look-alike and every letter marked for its script.
    pub(crate) marked_count: usize,
    /// Of those, the letters marked only for their script: they resemble
    /// no ASCII character (Han beside Latin). The rest resemble one.
    pub(crate) script_marks: usize,
    marked: Vec<Range<usize>>,
    /// Starts of letters marked only for their script.
    script_only: Vec<usize>,
    /// The scripts of the letters marked only for their script, in order
    /// of first appearance.
    scripts: Vec<Script>,
    /// Each marked code point and what a reader takes it for (its
    /// look-alike target), in order of first appearance.
    looks: Vec<(char, String)>,
    /// Clusters not in normalisation form C, with how they read (`reading`),
    /// in order of first appearance; and how many there are.
    forms: Vec<(String, String)>,
    pub(crate) uncomposed: usize,
    /// Where each cluster not in form C stands.
    uncomposed_at: Vec<Range<usize>>,
    /// Distinct composed (precomposed) letters with how they read, to tell
    /// when a decomposed one stands beside one that reads the same.
    composed: Vec<(String, String)>,
    /// Distinct clusters that carry a marked look-alike, with how they read.
    likes: Vec<(String, String)>,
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
        // One count per marked look-alike, however many rules mark it.
        notes
            .marked
            .sort_unstable_by_key(|range| (range.start, range.end));
        notes.marked.dedup();
        notes.marked_count = notes.marked.len();
        notes.script_marks = notes
            .marked
            .iter()
            .filter(|range| notes.script_only.contains(&range.start))
            .count();
        // A cluster not in form C is drawn as its composed letter and
        // underlined; its own note line says so (`uncomposed`).
        for (at, cluster) in text.grapheme_indices(true) {
            if cluster.is_ascii() {
                continue;
            }
            if not_composed(cluster) {
                notes.uncomposed += 1;
                notes.uncomposed_at.push(at..at + cluster.len());
                notes.marked.push(at..at + cluster.len());
                if notes.forms.iter().all(|(seen, _)| seen != cluster) {
                    notes.forms.push((cluster.to_owned(), reading(cluster)));
                }
            } else if DecomposingNormalizerBorrowed::new_nfd().normalize(cluster) != cluster
                && notes.composed.iter().all(|(seen, _)| seen != cluster)
            {
                notes.composed.push((cluster.to_owned(), reading(cluster)));
            }
        }
        for (at, cluster) in text.grapheme_indices(true) {
            let single = |c: char| cluster.chars().eq(std::iter::once(c));
            if !cluster.is_ascii()
                && !DISTINCT_BY_EYE.iter().any(|&c| single(c))
                && notes.looks.iter().any(|(c, _)| cluster.contains(*c))
                && notes
                    .marked
                    .iter()
                    .any(|range| range.start < at + cluster.len() && at < range.end)
                && notes.likes.iter().all(|(seen, _)| seen != cluster)
            {
                notes.likes.push((cluster.to_owned(), reading(cluster)));
            }
        }
        notes
            .marked
            .sort_unstable_by_key(|range| (range.start, range.end));
        // Join touching and overlapping ranges: a marked look-alike can sit
        // inside a decomposed cluster.
        notes.marked.dedup_by(|next, previous| {
            let joined = next.start <= previous.end;
            if joined {
                previous.end = previous.end.max(next.end);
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
                // A letter marked only for its script (Han in an ASCII word)
                // looks like nothing else: the note names its script.
                if let Some(target) = target(character) {
                    self.looks_like(character, target);
                } else {
                    self.script_only.push(base + at);
                    let script = scripts.get(character);
                    if !self.scripts.contains(&script) {
                        self.scripts.push(script);
                    }
                }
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

    /// Both kinds of mark the notes name, scripts first.
    #[cfg(test)]
    pub(crate) fn kinds(&self) -> impl Iterator<Item = String> + '_ {
        self.script_kinds()
            .map(str::to_owned)
            .chain(self.look_alikes().map(|(character, target)| {
                format!(
                    "“{character}” (U+{:04X}) looks like “{target}”",
                    u32::from(character)
                )
            }))
    }

    /// The scripts of the letters marked only for their script.
    pub(crate) fn script_kinds(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.scripts.iter().map(|&script| {
            PropertyNamesLong::<Script>::new()
                .get(script)
                .unwrap_or("another script")
        })
    }

    /// Where each cluster not in form C stands, in source bytes.
    pub(crate) fn uncomposed_at(&self) -> &[Range<usize>] {
        &self.uncomposed_at
    }

    /// Whether a one-line preview must send the reader to the full review.
    pub(crate) fn needs_full_review(&self) -> bool {
        self.right_to_left || self.marked_count > 0 || self.uncomposed > 0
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

/// How a composed cluster reads: each character as what a reader takes it
/// for (`target`), so `ḯ` and Greek `ΐ` read the same.
fn reading(cluster: &str) -> String {
    // A character drawn as its own marker (an invisible one) is not part of
    // how the letter itself reads; composition is applied before and after
    // reading look-alikes, as the font draws them.
    let nfc = ComposingNormalizerBorrowed::new_nfc();
    let read: String = nfc
        .normalize(cluster)
        .chars()
        .filter(|&character| !escaped(character))
        .map(|character| {
            if DISTINCT_BY_EYE.contains(&character) {
                return character.to_string();
            }
            target(character).unwrap_or_else(|| character.to_string())
        })
        .collect();
    nfc.normalize(&read).into_owned()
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
