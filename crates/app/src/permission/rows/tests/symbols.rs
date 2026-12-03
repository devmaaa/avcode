//! Look-alike digits, punctuation and symbols, and the false-mark rate in
//! generated sentences of four scripts, with and without typography.

use super::super::Notes;
use super::{marked, words};

#[test]
fn a_look_alike_digit_or_symbol_is_marked_wherever_it_stands() {
    for (source, expected) in [
        // The checker's operands.
        ("stat \u{1d7da}", "\u{1d7da}"),
        ("stat \u{2212}", "\u{2212}"),
        ("stat x\u{2212}1", "\u{2212}"),
        ("ls \u{ff12}", "\u{ff12}"),
        ("cat a\u{2215}b", "\u{2215}"),
        ("cat a\u{2044}b", "\u{2044}"),
        ("open example\u{2024}com", "\u{2024}"),
        ("echo \u{2010}x", "\u{2010}"),
        ("echo \u{2019}", "\u{2019}"),
        // Inside a word of another script too.
        ("поиск\u{2212}кэш", "\u{2212}"),
        // Not look-alikes under the tables: not marked.
        ("echo «x» \u{2014} \u{ff0d}", ""),
    ] {
        let (marks, count) = marked(source);
        assert_eq!(marks, expected, "{source:?}");
        assert_eq!(count, expected.chars().count(), "{source:?}");
        assert_eq!(
            Notes::new(source).needs_full_review(),
            count > 0,
            "{source:?}"
        );
    }
}

#[test]
fn the_note_says_what_a_symbol_resembles() {
    let notes = Notes::new("stat \u{1d7da} \u{2212}\u{2212} p\u{430}th");
    assert_eq!(
        notes.kinds().collect::<Vec<_>>(),
        [
            "Cyrillic",
            "“\u{430}” (U+0430) looks like “a”",
            "“\u{1d7da}” (U+1D7DA) looks like “2”",
            "“\u{2212}” (U+2212) looks like “-”",
        ]
    );
    assert_eq!(notes.marked_count, 4);
    let many = Notes::new("\u{2010}\u{2011}\u{2012}\u{2013}\u{2212}\u{2024}");
    // Every marked code point is named, so two values that differ only in
    // which one they use never share a note.
    let kinds: Vec<_> = many.kinds().collect();
    assert_eq!(kinds.len(), 6);
    assert_eq!(kinds[5], "“\u{2024}” (U+2024) looks like “.”");
}

/// Ordinary typographic punctuation and whether the Unicode security
/// tables map it to ASCII (and so mark it). Nothing here is exempt.
pub(super) const TYPOGRAPHY: &[(char, bool)] = &[
    ('\u{2018}', true),  // ‘
    ('\u{2019}', true),  // ’
    ('\u{201a}', true),  // ‚
    ('\u{201c}', true),  // “
    ('\u{201d}', true),  // ”
    ('\u{201e}', false), // „
    ('\u{00ab}', false), // «
    ('\u{00bb}', false), // »
    ('\u{2039}', true),  // ‹
    ('\u{203a}', true),  // ›
    ('\u{2010}', true),  // ‐ hyphen
    ('\u{2011}', true),  // ‑ non-breaking hyphen
    ('\u{2013}', true),  // – en dash
    ('\u{2014}', false), // — em dash
    ('\u{2026}', true),  // …
    ('\u{00b7}', false), // ·
    // Greek ano teleia: form C turns it into U+00B7, so it is spelled out.
    ('\u{0387}', true),
    ('\u{037e}', true),  // ; Greek question mark
    ('\u{00a0}', false), // no-break space
    ('\u{202f}', false), // narrow no-break space
    ('\u{2116}', true),  // №
    ('\u{00d7}', true),  // ×
];

#[test]
fn typographic_punctuation_is_marked_exactly_where_the_tables_map_it() {
    for &(character, ascii) in TYPOGRAPHY {
        let source = format!("слово{character}слово");
        // Marked: a look-alike, or (U+0387) not in composed form.
        assert_eq!(
            Notes::new(&source).marks(0).next().is_some(),
            ascii,
            "U+{:04X}",
            u32::from(character)
        );
    }
}

/// Each word set with the words the rule marks in it, pinned.
const SETS: &[(&str, &str, &[&str])] = &[
    (
        "Russian",
        words::RUSSIAN,
        &[
            "а", "гора", "его", "её", "о", "об", "оса", "с", "сера", "со", "сор", "у", "ухо",
        ],
    ),
    (
        "Ukrainian",
        words::UKRAINIAN,
        &["гора", "рух", "у", "і", "їх", "її"],
    ),
    (
        "Greek",
        words::GREEK,
        &["αύριο", "για", "να", "ναι", "ο", "οι", "σου"],
    ),
    (
        "Armenian",
        words::ARMENIAN,
        &["այո", "այս", "հաց", "ու", "ֆայլ"],
    ),
    (
        "accented Latin",
        words::ACCENTED_LATIN,
        &["kılıç", "ærø", "ılık", "ışık"],
    ),
];

/// The word sets inside generated sentences of their own script: plain,
/// and with typographic punctuation. Marked words and punctuation are
/// pinned, so a change to the rule shows here.
#[test]
#[expect(clippy::print_stdout, reason = "prints the measured false-mark rate")]
fn false_marks_in_generated_sentences_are_measured() {
    let typography: Vec<char> = "“”’«»–—…\u{a0}".chars().collect();
    let mut report = Vec::new();
    let mut differ = Vec::new();
    for &(language, words, expected) in SETS {
        let words: Vec<_> = words
            .split_whitespace()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut seed: u64 = 0x5eed;
        let mut next = |bound: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % bound
        };
        let (mut occurrences, mut marked_occurrences, mut marked_sentences) = (0, 0, 0);
        let mut typeset_marked = 0;
        let mut marked_words = std::collections::BTreeSet::new();
        let mut marked_marks = std::collections::BTreeSet::new();
        const SENTENCES: usize = 2000;
        for _ in 0..SENTENCES {
            let (mut plain, mut typeset) = (String::new(), String::new());
            let mut ranges = Vec::new();
            for index in 0..6 + next(5) {
                if index > 0 {
                    plain.push(' ');
                    typeset.push(' ');
                }
                let word = words[next(words.len())];
                ranges.push((plain.len()..plain.len() + word.len(), word));
                plain.push_str(word);
                typeset.push_str(word);
                if next(3) == 0 {
                    typeset.push(typography[next(typography.len())]);
                }
            }
            plain.push('.');
            typeset.push('.');
            let notes = Notes::new(&plain);
            marked_sentences += usize::from(notes.marked_count > 0);
            for (range, word) in ranges {
                occurrences += 1;
                if notes
                    .marks(range.start)
                    .next()
                    .is_some_and(|mark| mark.start < range.end)
                {
                    marked_occurrences += 1;
                    marked_words.insert(word);
                }
            }
            let typeset_notes = Notes::new(&typeset);
            typeset_marked += usize::from(typeset_notes.marked_count > 0);
            for range in typeset_notes.marks(0) {
                marked_marks.extend(
                    typeset[range.clone()]
                        .chars()
                        .filter(|c| typography.contains(c)),
                );
            }
        }
        report.push(format!(
            "{language}: {:.1}% of word occurrences and {:.1}% of {SENTENCES} sentences marked; \
             with typography {:.1}% of sentences; marked punctuation {marked_marks:?}; \
             marked words {marked_words:?}",
            marked_occurrences as f64 * 100. / occurrences as f64,
            marked_sentences as f64 * 100. / SENTENCES as f64,
            typeset_marked as f64 * 100. / SENTENCES as f64,
        ));
        let punctuation: String = marked_marks.into_iter().collect();
        if marked_words.into_iter().collect::<Vec<_>>() != expected || punctuation != "–’“”…"
        {
            differ.push(language);
        }
    }
    println!("{}", report.join("\n"));
    assert!(
        differ.is_empty(),
        "{differ:?} differ:\n{}",
        report.join("\n")
    );
}
