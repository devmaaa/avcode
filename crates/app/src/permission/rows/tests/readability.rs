//! Marks and inline code-point spellings per 100 source characters, on the
//! checker's samples and on the word and sentence sets (the readability
//! table). Prints only; the numbers go in the report.

use super::words;
use crate::permission::value::ValueLine;

/// Underlined source characters: look-alikes and decomposed letters.
fn marks(line: &ValueLine) -> usize {
    let marked = line.marked();
    marked.resembling + marked.script + decomposed(line)
}

fn decomposed(line: &ValueLine) -> usize {
    line.marked().uncomposed
}

/// Code points spelled inline (`⟨U+…⟩`), as the checker counted them.
fn spellings(line: &ValueLine) -> usize {
    line.markers()
        .iter()
        .filter(|range| line.text()[(*range).clone()].starts_with("⟨U+"))
        .count()
}

fn measure<'a>(values: impl IntoIterator<Item = &'a str>) -> (usize, usize, usize) {
    let (mut characters, mut marked, mut spelled) = (0, 0, 0);
    for value in values {
        let line = ValueLine::of(value);
        characters += value.chars().count();
        marked += marks(&line);
        spelled += spellings(&line);
    }
    (characters, marked, spelled)
}

#[test]
#[expect(clippy::print_stdout, reason = "prints the readability table")]
fn readability_per_hundred_characters() {
    let samples: &[(&str, &str)] = &[
        ("command", "git status --short --branch"),
        ("Russian path", "cat '/Проекты/Новые данные/Отчёт.txt'"),
        ("accented path, composed", "cat '/Café/München/résumé.txt'"),
        (
            "accented path, decomposed",
            "cat '/Cafe\u{301}/Mu\u{308}nchen/re\u{301}sume\u{301}.txt'",
        ),
        ("English typography", "She said, “It’s ready”—then left…"),
        (
            "English dashes",
            "Use a short–long range, a pre‐flight step, and a non‑breaking space.",
        ),
    ];
    let typography: Vec<char> = "“”’«»–—…".chars().collect();
    let mut table = Vec::new();
    for &(name, value) in samples {
        table.push((name.to_owned(), measure([value])));
    }
    for (name, set) in [
        ("Russian", words::RUSSIAN),
        ("Ukrainian", words::UKRAINIAN),
        ("Greek", words::GREEK),
        ("Armenian", words::ARMENIAN),
        ("accented Latin", words::ACCENTED_LATIN),
    ] {
        let words: Vec<&str> = set.split_whitespace().collect();
        table.push((format!("{name} words"), measure(words.iter().copied())));
        let mut seed: u64 = 0x5eed;
        let mut next = |bound: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % bound
        };
        let sentences: Vec<String> = (0..2000)
            .map(|_| {
                let mut sentence = String::new();
                for index in 0..6 + next(5) {
                    if index > 0 {
                        sentence.push(' ');
                    }
                    sentence.push_str(words[next(words.len())]);
                    if next(3) == 0 {
                        sentence.push(typography[next(typography.len())]);
                    }
                }
                sentence.push('.');
                sentence
            })
            .collect();
        table.push((
            format!("{name} typeset sentences"),
            measure(sentences.iter().map(String::as_str)),
        ));
    }
    for (name, (characters, marked, spelled)) in table {
        let per = |count: usize| count as f64 * 100. / characters as f64;
        println!(
            "READABILITY {name}: {characters} characters, marks {:.2}, inline spellings {:.2} per 100",
            per(marked),
            per(spelled)
        );
    }
}
