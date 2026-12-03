//! What a person sees of a reviewed value on each surface, and pairs of
//! values generated from the look-alike data itself, for the property that
//! two different values never draw alike. Used by the unit property test
//! and by the off-screen pixel sample that keeps this model honest.

use std::ops::Range;
use std::sync::OnceLock;

use icu_properties::{CodePointMapData, props::GeneralCategory};

use super::rows::{self, Kind, Notes, Text};
use super::value::{self, ValueLine};

/// One drawn piece: literal text by what a reader takes it for, a marker by
/// its spelling, and whether it is underlined.
pub(crate) type Seen = Vec<(String, bool, bool)>;

/// What a reader takes a literal character for: its look-alike target, or
/// the character itself.
fn read(text: &str) -> String {
    // A decomposed letter draws as its composed form, and so does a
    // look-alike base under an accent once read as its target.
    let nfc = icu_normalizer::ComposingNormalizerBorrowed::new_nfc();
    let mapped: String = nfc
        .normalize(text)
        .chars()
        .map(|character| {
            // The table's punctuation looks different from one another.
            if rows::DISTINCT_BY_EYE.contains(&character) {
                return character.to_string();
            }
            rows::target(character).unwrap_or_else(|| character.to_string())
        })
        .collect();
    nfc.normalize(&mapped).into_owned()
}

/// The permission review: its rows and the note that belongs to its card.
pub(crate) fn review(value: &str) -> (Seen, String) {
    let notes = Notes::new(value);
    let spell = rows::ambiguous([&notes]);
    let text = Text::spelling(value, &spell);
    let mut seen = Vec::new();
    for row in text.wrap(value, rows::MAX_CELLS) {
        for piece in text.pieces(value, &row) {
            let marked = notes
                .marks(piece.start)
                .next()
                .is_some_and(|mark| mark.start < piece.start + piece.text.len());
            let spelling = match piece.kind {
                Kind::Text => read(piece.text),
                Kind::OrphanMark => format!("◌{}", read(piece.text)),
                Kind::Escape | Kind::LineBreak => piece.display().into_owned(),
            };
            seen.push((spelling, piece.kind != Kind::Text, marked));
        }
    }
    let kinds: Vec<String> = notes.kinds().collect();
    let note = if notes.marked_count > 0 {
        value::note(notes.marked_count, &kinds)
    } else {
        String::new()
    };
    (seen, note)
}

/// A value line as drawn: literal segments read, markers spelled, marks.
pub(crate) fn line(line: &ValueLine) -> Seen {
    let mut cuts: Vec<usize> = [0, line.text.len()]
        .into_iter()
        .chain(
            line.marks
                .iter()
                .chain(&line.markers)
                .flat_map(|range| [range.start, range.end]),
        )
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    let within = |ranges: &[Range<usize>], at: usize| {
        ranges
            .iter()
            .any(|range| range.start <= at && at < range.end)
    };
    cuts.windows(2)
        .map(|pair| {
            let text = &line.text[pair[0]..pair[1]];
            let marker = within(&line.markers, pair[0]);
            let spelling = if marker { text.to_owned() } else { read(text) };
            (spelling, marker, within(&line.marks, pair[0]))
        })
        .collect()
}

/// Every group of two or more code points that a reader takes for the same
/// thing, from the confusable data itself (UTS #39 skeletons with an ASCII
/// target, and letters over a look-alike base).
pub(crate) fn groups() -> &'static [(String, Vec<char>)] {
    static GROUPS: OnceLock<Vec<(String, Vec<char>)>> = OnceLock::new();
    GROUPS.get_or_init(|| {
        let category = CodePointMapData::<GeneralCategory>::new();
        let mut by_target: std::collections::BTreeMap<String, Vec<char>> =
            std::collections::BTreeMap::new();
        for character in (0x80..0x2_0000).filter_map(char::from_u32) {
            if matches!(
                category.get(character),
                GeneralCategory::Unassigned
                    | GeneralCategory::PrivateUse
                    | GeneralCategory::Surrogate
                    | GeneralCategory::Control
            ) {
                continue;
            }
            if let Some(target) = rows::target(character) {
                by_target.entry(target).or_default().push(character);
            }
        }
        // The plain character a look-alike is taken for (ASCII `a`, Latin
        // `ö`) belongs to its group too.
        for (target, members) in &mut by_target {
            let mut plain = target.chars();
            if let (Some(character), None) = (plain.next(), plain.next()) {
                members.push(character);
            }
        }
        by_target
            .into_iter()
            .filter(|(_, members)| members.len() > 1)
            .collect()
    })
}

/// Where a look-alike stands: alone, beside ASCII, beside another script,
/// under an accent, beside markers, and twice in one value.
const PLACES: &[&str] = &[
    "{}",
    "Pre{}flight",
    "cat 'Project/{}'",
    "\u{65b0}{}",
    "{}\u{8cc7}\u{6599}",
    "{}\u{308}",
    "{}\u{301}",
    "\u{200b}{}",
    "{} {}",
];

/// Pairs of different values that differ only in which member of one
/// look-alike group they use, at one or both places of a template.
pub(crate) fn pairs(count: usize, seed: u64) -> Vec<(String, String)> {
    let groups = groups();
    let mut state = seed;
    let mut next = |bound: usize| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as usize % bound
    };
    (0..count)
        .map(|_| {
            let (_, members) = &groups[next(groups.len())];
            let first = members[next(members.len())];
            let mut second = members[next(members.len())];
            if second == first {
                second = members
                    [(members.iter().position(|&m| m == first).unwrap_or(0) + 1) % members.len()];
            }
            let place = PLACES[next(PLACES.len())];
            let fill = |a: char, b: char| {
                place
                    .replacen("{}", &a.to_string(), 1)
                    .replacen("{}", &b.to_string(), 1)
            };
            if place.matches("{}").count() == 2 {
                // The checker's command shape: the same twice, against one
                // of each.
                (fill(first, first), fill(first, second))
            } else {
                (fill(first, first), fill(second, second))
            }
        })
        .collect()
}
