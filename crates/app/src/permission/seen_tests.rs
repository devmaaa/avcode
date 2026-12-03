//! What a person can see, not only the draw string: two different sources
//! never look the same once shaping has had its way. A literal piece is
//! modelled by its UTS #39 skeleton (canonical decomposition plus the
//! confusable mapping), so precomposed and decomposed letters, invisible
//! characters and look-alikes under a diacritic all count as identical
//! unless a marker or a mark tells them apart.

use std::collections::HashMap;

use super::rows::{Kind, Notes, Text};
use super::value::ValueLine;

/// The families the seventh check found: compositions, ignorables, blank
/// values and diacritics over look-alikes (in a mixed-script token).
const UNITS: &[&str] = &[
    "\u{e9}",
    "e\u{301}",
    "e\u{323}\u{301}",
    "e\u{301}\u{323}",
    "\u{1eb9}\u{301}",
    "\u{c5}",
    "\u{212b}",
    "A\u{30a}",
    "\u{fe0e}",
    "\u{fe0f}",
    "\u{e0041}",
    "\u{200d}",
    "\u{2060}",
    "\u{34f}",
    " ",
    "\u{a0}",
    "\t",
    "\u{65b0}\u{f6}",
    "\u{65b0}\u{4e7}",
    "\u{65b0}\u{43e}\u{308}",
    "\u{65b0}o\u{308}",
    "\u{65b0}\u{43e}",
    "\u{65b0}o",
    "a",
    "e",
    "o",
];

fn generated() -> Vec<String> {
    let mut seed: u64 = 0x0007_5eed;
    let mut next = |bound: usize| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % bound
    };
    let mut strings: Vec<String> = (0..20_000)
        .map(|_| (0..next(6)).map(|_| UNITS[next(UNITS.len())]).collect())
        .collect();
    for pair in [
        ["résumé", "re\u{301}sume\u{301}"],
        ["one place", "one\u{fe0e} place"],
        ["\u{65b0}\u{f6}", "\u{65b0}\u{4e7}"],
        ["", " "],
    ] {
        strings.extend(pair.map(str::to_owned));
    }
    strings.sort();
    strings.dedup();
    strings
}

fn skeleton(text: &str) -> String {
    unicode_security::skeleton(text).collect()
}

/// A drawn piece as a person sees it: a marker by its spelling, literal
/// text by its skeleton, and whether it is underlined.
type Seen = Vec<(String, bool, bool)>;

fn row_review(source: &str) -> Seen {
    let text = Text::new(source);
    let notes = Notes::new(source);
    let mut seen = Vec::new();
    for row in text.wrap(source, super::rows::MAX_CELLS) {
        for piece in text.pieces(source, &row) {
            let marked = notes
                .marks(piece.start)
                .next()
                .is_some_and(|mark| mark.start < piece.start + piece.text.len());
            let marker = !matches!(piece.kind, Kind::Text);
            let spelling = if marker {
                piece.display().into_owned()
            } else {
                skeleton(piece.text)
            };
            seen.push((spelling, marker, marked));
        }
    }
    seen
}

fn value(source: &str) -> Seen {
    let line = ValueLine::of(source);
    let mut cuts: Vec<usize> = [0, line.text.len()]
        .into_iter()
        .chain(
            line.marks
                .iter()
                .chain(&line.markers)
                .flat_map(|r| [r.start, r.end]),
        )
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    let within = |ranges: &[std::ops::Range<usize>], at: usize| {
        ranges
            .iter()
            .any(|range| range.start <= at && at < range.end)
    };
    cuts.windows(2)
        .map(|pair| {
            let text = &line.text[pair[0]..pair[1]];
            let marker = within(&line.markers, pair[0]);
            let spelling = if marker {
                text.to_owned()
            } else {
                skeleton(text)
            };
            (spelling, marker, within(&line.marks, pair[0]))
        })
        .collect()
}

/// Narrowed in the ninth pass: two values that differ only in how a letter
/// is decomposed (the same Unicode NFC) may look alike when shown apart;
/// the exact spelling tells them apart. Anything else must look different.
fn distinct(sources: &[String], seen: impl Fn(&str) -> Seen) {
    let nfc = icu_normalizer::ComposingNormalizerBorrowed::new_nfc();
    let mut drawn: HashMap<Seen, &str> = HashMap::new();
    for source in sources {
        if let Some(other) = drawn.insert(seen(source), source) {
            assert_eq!(
                nfc.normalize(other),
                nfc.normalize(source),
                "{other:?} and {source:?} look the same"
            );
            assert_ne!(
                super::exact::spelling(other),
                super::exact::spelling(source),
                "{other:?} and {source:?} have the same exact spelling"
            );
        }
    }
}

#[test]
fn different_reviews_never_look_the_same() {
    let sources: Vec<_> = generated().into_iter().filter(|s| !s.is_empty()).collect();
    distinct(&sources, |source| {
        let (rows, note) = super::drawn::review(source);
        let mut seen = row_review(source);
        seen.extend(rows);
        seen.push((note, false, false));
        seen
    });
}

#[test]
fn different_values_never_look_the_same() {
    distinct(&generated(), |source| {
        let line = ValueLine::of(source);
        let mut seen = value(source);
        // The note under the value: its count, kinds and decomposed letters.
        seen.push((
            format!("{} {:?} {}", line.marked_count, line.kinds, line.uncomposed),
            false,
            false,
        ));
        seen
    });
}
