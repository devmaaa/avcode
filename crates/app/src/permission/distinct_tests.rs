//! Two different byte strings never draw the same: not in the row review,
//! and not as an exact value drawn on its own (a question option, a launch
//! model or folder, a grant's subject and folder).

use std::collections::HashMap;

use super::rows::{self, Kind, Notes, Text};
use super::value::ValueLine;

/// Characters that stress the spelling: real invisibles and controls, the
/// characters markers are made of, the letters escape spellings use,
/// look-alikes, marks and line breaks.
const ALPHABET: &[&str] = &[
    "\u{200b}", "⟨", "⟩", "U", "+", "2", "0", "B", "T", "A", "L", "F", "\t", "\n", "◌", "\u{301}",
    "a", "\u{430}", " ", "“", "”", "\u{2212}", "-", "·", "x", "/", "新",
];

fn generated(count: usize, longest: usize) -> Vec<String> {
    let mut seed: u64 = 0x05ee_db1a;
    let mut next = |bound: usize| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % bound
    };
    let mut strings: Vec<String> = (0..count)
        .map(|_| {
            (0..next(longest + 1))
                .map(|_| ALPHABET[next(ALPHABET.len())])
                .collect()
        })
        .collect();
    // The checker's pair.
    strings.push("local\u{200b}folder".into());
    strings.push("local⟨U+200B⟩folder".into());
    strings.sort();
    strings.dedup();
    strings
}

/// Assert that no two different sources draw the same.
fn distinct<T: std::hash::Hash + Eq + std::fmt::Debug>(
    sources: &[String],
    draw: impl Fn(&str) -> T,
) {
    let mut seen: HashMap<T, &str> = HashMap::new();
    for source in sources {
        if let Some(other) = seen.insert(draw(source), source) {
            panic!("{other:?} and {source:?} draw the same");
        }
    }
}

/// The row review: each piece's spelling, whether it is a marker, and the
/// marks, over the rows at a narrow width.
fn row_review(source: &str) -> Vec<(String, bool, bool)> {
    let text = Text::new(source);
    let notes = Notes::new(source);
    let mut drawn = Vec::new();
    for row in text.wrap(source, rows::MAX_CELLS) {
        for piece in text.pieces(source, &row) {
            let marked = notes
                .marks(piece.start)
                .next()
                .is_some_and(|mark| mark.start < piece.start + piece.text.len());
            drawn.push((
                piece.display().into_owned(),
                !matches!(piece.kind, Kind::Text),
                marked,
            ));
        }
    }
    drawn
}

fn value(
    line: &ValueLine,
) -> (
    String,
    Vec<std::ops::Range<usize>>,
    Vec<std::ops::Range<usize>>,
) {
    (
        line.text().to_owned(),
        line.marks().to_vec(),
        line.markers().to_vec(),
    )
}

#[test]
fn a_real_control_and_its_spelled_out_escape_draw_differently() {
    let real = ValueLine::of("local\u{200b}folder");
    let literal = ValueLine::of("local⟨U+200B⟩folder");
    assert_ne!(value(&real), value(&literal));
    // The literal brackets are escaped, the real control is a marker.
    assert_eq!(literal.text(), "local⟨U+27E8⟩U+200B⟨U+27E9⟩folder");
    assert_eq!(real.markers().len(), 1);
    assert_eq!(literal.markers().len(), 2);
    // A literal dotted circle cannot pass for an orphan mark's marker.
    assert_ne!(
        value(&ValueLine::of("\u{25cc}\u{301}")),
        value(&ValueLine::of("\u{301}"))
    );
}

#[test]
fn different_sources_never_draw_the_same_in_the_row_review() {
    let sources = generated(20_000, 8);
    distinct(&sources, row_review);
    // Without marks and marker styles, the spelling alone is distinct too.
    distinct(&sources, |source| {
        row_review(source)
            .into_iter()
            .map(|(display, ..)| display)
            .collect::<String>()
    });
}

#[test]
fn different_values_never_draw_the_same() {
    let sources = generated(20_000, 8);
    distinct(&sources, |source| value(&ValueLine::of(source)));
    // A launch's model, with each mode the card can name.
    for mode in ["Ask", "Read only", "Full access"] {
        distinct(&sources, |model| {
            value(&super::review::launch_summary("Codex", model, mode))
        });
    }
    // A launch folder line.
    distinct(&sources, |folder| {
        value(&ValueLine::default().words("Folder: ").value(folder))
    });
}

#[test]
fn different_grant_subjects_and_folders_never_draw_the_same() {
    let parts = generated(400, 5);
    let mut keys = Vec::new();
    for subject in parts.iter().filter(|part| !part.is_empty()) {
        for folder in parts.iter().take(40) {
            keys.push(serde_json::json!(["codex-command", folder, subject]).to_string());
        }
    }
    distinct(&keys, |key| value(&super::grant::scope(key).words(0)));
}
