//! The property, stated once: two different values never draw alike on any
//! surface. Values come from the look-alike data (`drawn::pairs`).

use super::drawn::{self, line, review};
use super::value;
use super::value::ValueLine;

const PAIRS: usize = 20_000;

#[test]
fn the_look_alike_data_has_groups_to_draw_from() {
    let groups = drawn::groups();
    assert!(groups.len() > 100, "{} groups", groups.len());
    let hyphen = groups
        .iter()
        .find(|(target, _)| target == "-")
        .map(|(_, m)| m);
    assert!(
        hyphen
            .is_some_and(|members| members.contains(&'\u{2010}') && members.contains(&'\u{2011}'))
    );
    let accent = groups
        .iter()
        .find(|(target, _)| target == "\u{f6}")
        .map(|(_, m)| m);
    assert!(
        accent.is_some_and(|members| members.contains(&'\u{4e7}')),
        "{accent:?}"
    );
}

#[test]
fn two_different_values_never_draw_alike_on_any_surface() {
    let failures: Vec<_> = drawn::pairs(PAIRS, 0x08_5eed)
        .into_iter()
        .filter_map(|(a, b)| alike(&a, &b).map(|surface| format!("{surface} {a:?} {b:?}")))
        .collect();
    assert!(
        failures.is_empty(),
        "{} of {PAIRS} pairs draw alike, first: {:?}",
        failures.len(),
        &failures[..failures.len().min(12)]
    );
}

/// The first surface on which two different values draw alike, if any.
fn alike(a: &str, b: &str) -> Option<&'static str> {
    if review(a) == review(b) {
        return Some("review");
    }
    let together = ValueLine::choices([a, b], &crate::permission::rows::Spell::new());
    if line(&together[0]) == line(&together[1]) {
        return Some("choices");
    }
    let alone = |value: &str| {
        let lines = ValueLine::choices([value], &crate::permission::rows::Spell::new());
        (line(&lines[0]), choices_note(&lines))
    };
    if alone(a) == alone(b) {
        return Some("choice");
    }
    let answer =
        |value: &str| line(&ValueLine::answers([value], &crate::permission::rows::Spell::new())[0]);
    (answer(a) == answer(b)).then_some("answer")
}

/// The checker's cases, which the generator must also produce.
#[test]
fn the_checkers_pairs_draw_differently() {
    for (a, b) in [
        ("Pre\u{2010}flight", "Pre\u{2011}flight"),
        ("Project/\u{f6}", "Project/\u{4e7}"),
        (
            "cat 'Project/Pre\u{2010}flight' 'Project/Pre\u{2011}flight' 'Project/Pre\u{2010}flight'",
            "cat 'Project/Pre\u{2010}flight' 'Project/Pre\u{2011}flight' 'Project/Pre\u{2011}flight'",
        ),
    ] {
        assert_ne!(review(a), review(b), "{a:?}");
        let together = ValueLine::choices([a, b], &crate::permission::rows::Spell::new());
        assert_ne!(line(&together[0]), line(&together[1]), "{a:?}");
        assert_ne!(
            line(&ValueLine::answers([a], &crate::permission::rows::Spell::new())[0]),
            line(&ValueLine::answers([b], &crate::permission::rows::Spell::new())[0]),
            "{a:?}"
        );
    }
}

/// A deeper search than the always-on test: run by hand with `--ignored`.
#[test]
#[ignore = "half a million pairs; run by hand"]
fn a_deeper_search_finds_no_pair_that_draws_alike() {
    for seed in 1..=5_u64 {
        let found: Vec<_> = drawn::pairs(100_000, seed)
            .into_iter()
            .filter(|(a, b)| alike(a, b).is_some())
            .take(12)
            .collect();
        assert!(found.is_empty(), "seed {seed}: {found:?}");
    }
}

/// The note under a question's choices.
fn choices_note(lines: &[ValueLine]) -> String {
    let marked: usize = lines.iter().map(|line| line.marked_count).sum();
    let mut kinds: Vec<String> = Vec::new();
    for kind in lines.iter().flat_map(|line| line.kinds.iter()) {
        if !kinds.contains(kind) {
            kinds.push(kind.clone());
        }
    }
    if marked > 0 {
        value::note(marked, &kinds)
    } else {
        String::new()
    }
}
