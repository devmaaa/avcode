//! The exact spelling of a reviewed value: the guarantee that two different
//! values never read alike, whatever a font draws. Printable ASCII stands
//! for itself; every other code point, and a space at either end, is its
//! marker (`⟨U+00E9⟩`, `⟨TAB⟩`, `⟨LF⟩`). The marker characters are not
//! ASCII, so they are markers themselves when they occur in a value: a
//! spelling decodes to exactly one value, the original bytes.

/// How one source character is spelled: itself, or a marker.
pub(crate) enum Spelled {
    Itself(char),
    Marker(String),
}

/// Whether `character` stands for itself in the exact spelling, given
/// whether it is a space at either end of the value.
pub(crate) fn spell(character: char, at_edge: bool) -> Spelled {
    match character {
        ' ' if at_edge => Spelled::Marker("⟨U+0020⟩".into()),
        ' '..='~' => Spelled::Itself(character),
        '\t' => Spelled::Marker("⟨TAB⟩".into()),
        '\n' => Spelled::Marker("⟨LF⟩".into()),
        _ => Spelled::Marker(format!("⟨U+{:04X}⟩", u32::from(character))),
    }
}

/// The byte ranges of `value` that are white space at either end.
pub(crate) fn edges(value: &str) -> (usize, usize) {
    let lead = value.len() - value.trim_start_matches(char::is_whitespace).len();
    let trail = value.trim_end_matches(char::is_whitespace).len();
    (lead, trail)
}

/// The exact spelling of `value`. An empty value is `⟨empty⟩`.
pub(crate) fn spelling(value: &str) -> String {
    if value.is_empty() {
        return "⟨empty⟩".into();
    }
    let (lead, trail) = edges(value);
    let mut spelling = String::with_capacity(value.len());
    for (at, character) in value.char_indices() {
        match spell(character, at < lead || at >= trail) {
            Spelled::Itself(character) => spelling.push(character),
            Spelled::Marker(marker) => spelling.push_str(&marker),
        }
    }
    spelling
}

/// The value an exact spelling stands for, or `None` if it is not one.
#[cfg(test)]
pub(crate) fn decode(spelling: &str) -> Option<String> {
    if spelling == "⟨empty⟩" {
        return Some(String::new());
    }
    let mut value = String::with_capacity(spelling.len());
    let mut rest = spelling;
    while let Some(character) = rest.chars().next() {
        if character == '⟨' {
            let end = rest.find('⟩')?;
            let name = &rest[character.len_utf8()..end];
            value.push(match name {
                "TAB" => '\t',
                "LF" => '\n',
                _ => char::from_u32(u32::from_str_radix(name.strip_prefix("U+")?, 16).ok()?)?,
            });
            rest = &rest[end + '⟩'.len_utf8()..];
        } else if (' '..='~').contains(&character) {
            value.push(character);
            rest = &rest[1..];
        } else {
            return None;
        }
    }
    (!value.is_empty()).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::{decode, spelling};

    /// Every kind of character the spelling must keep apart: ASCII, the
    /// marker characters, the spelling of a marker in ASCII, controls,
    /// spaces, invisibles, look-alikes, characters with no glyph, and
    /// characters outside the Basic Multilingual Plane.
    const ALPHABET: &[&str] = &[
        "a",
        " ",
        "~",
        "\t",
        "\n",
        "\r",
        "\0",
        "⟨",
        "⟩",
        "◌",
        "U",
        "+",
        "0",
        "2",
        "B",
        "T",
        "A",
        "L",
        "F",
        "e",
        "m",
        "p",
        "t",
        "y",
        "\u{200b}",
        "\u{a0}",
        "\u{301}",
        "\u{e9}",
        "\u{430}",
        "\u{2010}",
        "\u{2011}",
        "\u{13460}",
        "\u{13461}",
        "\u{18d80}",
        "\u{10ffff}",
        "\u{e000}",
        "\u{fe0f}",
        "\u{7f}",
        "\u{80}",
    ];

    #[test]
    fn the_spelling_is_ascii_or_markers_and_round_trips_to_the_bytes() {
        let mut seed: u64 = 0x0009_5eed;
        let mut next = |bound: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % bound
        };
        let mut seen = std::collections::HashMap::new();
        for _ in 0..50_000 {
            let value: String = (0..next(7))
                .map(|_| ALPHABET[next(ALPHABET.len())])
                .collect();
            let spelled = spelling(&value);
            assert_eq!(
                decode(&spelled).as_deref(),
                Some(value.as_str()),
                "{value:?} {spelled:?}"
            );
            // Outside the markers, only printable ASCII.
            let mut outside = spelled.as_str();
            while let Some(start) = outside.find('⟨') {
                assert!(
                    outside[..start].bytes().all(|b| (b' '..=b'~').contains(&b)),
                    "{spelled:?}"
                );
                let end = outside[start..].find('⟩').expect("a closed marker") + start;
                outside = &outside[end + '⟩'.len_utf8()..];
            }
            assert!(
                outside.bytes().all(|b| (b' '..=b'~').contains(&b)),
                "{spelled:?}"
            );
            if let Some(other) = seen.insert(spelled.clone(), value.clone()) {
                assert_eq!(other, value, "two values share {spelled:?}");
            }
        }
    }

    #[test]
    fn the_review_rows_draw_exactly_the_spelling() {
        use crate::permission::rows::Text;
        for value in ["a\u{e9}\t\u{13460} ", " ⟨x⟩\n\u{200b}", "plain"] {
            let text = Text::exact(value);
            let drawn: String = text
                .wrap(value, 400)
                .iter()
                .flat_map(|row| {
                    text.pieces(value, row)
                        .map(|piece| piece.display().into_owned())
                        .collect::<Vec<_>>()
                })
                .collect();
            assert_eq!(drawn, spelling(value), "{value:?}");
        }
    }

    #[test]
    fn the_checkers_pairs_have_different_spellings() {
        for (a, b) in [
            ("sign-\u{13460}", "sign-\u{13461}"),
            ("tag-\u{18d80}", "tag-\u{18d81}"),
            ("Archive", "Archive "),
            ("A\u{200b}B", "A⟨U+200B⟩B"),
            ("A\nB", "A⟨LF⟩B"),
            ("", " "),
        ] {
            assert_ne!(spelling(a), spelling(b), "{a:?}");
        }
        assert_eq!(spelling("Archive "), "Archive⟨U+0020⟩");
        assert_eq!(spelling("A⟨U+200B⟩B"), "A⟨U+27E8⟩U+200B⟨U+27E9⟩B");
    }
}
