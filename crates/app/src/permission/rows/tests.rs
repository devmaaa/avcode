use super::*;

mod words;

#[test]
fn row_ranges_reconstruct_every_original_byte() {
    let adversarial = [
        "x".repeat(1 << 20),
        "    ".repeat(1 << 18),
        " абв     \n\n\t🦀\u{301}\u{200d}\u{202e}\r\n end  \n".to_owned(),
        "a\u{301}".repeat(4096),
        "b".to_owned() + &"\u{301}".repeat(4096),
        "x a\u{301}\u{316}\u{300}\u{317}\u{302}\u{318} e\u{301} ".repeat(2048),
        "⟨TAB⟩ \u{202e}עברית بالعربية \u{10ffff}\0\u{2800}\u{feff}".repeat(350),
        (0..=0x10ffff)
            .step_by(11)
            .filter_map(char::from_u32)
            .collect(),
    ];
    for source in &adversarial {
        let text = Text::new(source);
        for plan in std::iter::once(&text).chain(
            text.with_fallback(source, |piece| {
                !piece.text.contains('🦀') && !(has_marks(piece.text) && piece.text.len() > 8)
            })
            .as_ref(),
        ) {
            for columns in [MAX_CELLS, 19, 37, 81, 117] {
                let rows = plan.wrap(source, columns);
                let recovered: String =
                    rows.iter().map(|row| &source[row.source.clone()]).collect();
                assert_eq!(recovered.as_bytes(), source.as_bytes(), "columns {columns}");
                for row in rows {
                    assert!(row.cells <= columns, "{row:?}");
                    let mut at = row.source.start;
                    let mut width = 0;
                    for piece in plan.pieces(source, &row) {
                        assert_eq!(piece.start, at);
                        at += piece.text.len();
                        let cells = match piece.kind {
                            Kind::Escape | Kind::LineBreak => piece.display().chars().count(),
                            _ => piece.text.width().clamp(1, 2),
                        };
                        assert_eq!(piece.cells, cells);
                        width += piece.cells;
                    }
                    assert_eq!(width, row.cells);
                    assert_eq!(at, row.source.end);
                }
            }
        }
    }
}

#[test]
fn clusters_keep_their_base_and_source_width() {
    let source = "a\u{301} 한 資 👩🏽‍💻 α Ж";
    let text = Text::new(source);
    let rows = text.wrap(source, 40);
    let pieces: Vec<_> = text
        .pieces(source, &rows[0])
        .map(|piece| (piece.text, piece.cells))
        .collect();
    for expected in [
        ("a\u{301}", 1),
        ("한", 2),
        ("資", 2),
        ("👩🏽‍💻", 2),
        ("α", 1),
        ("Ж", 1),
    ] {
        assert!(pieces.contains(&expected), "{pieces:?}");
    }
    assert_eq!(text.display(source), source);
}

#[test]
fn an_unreadable_stack_of_marks_is_drawn_as_code_points() {
    let source = "a\u{301}\u{316}\u{300} e\u{301}";
    let text = Text::new(source);
    // The face decides; here it refuses every stack of marks.
    let fallback = text
        .with_fallback(source, |piece| {
            !has_marks(piece.text) || piece.text.len() < 4
        })
        .unwrap();
    assert_eq!(
        fallback.display(source),
        "⟨U+0061⟩⟨U+0301⟩⟨U+0316⟩⟨U+0300⟩ e\u{301}"
    );
    let rows = fallback.wrap(source, MAX_CELLS);
    let recovered: String = rows.iter().map(|row| &source[row.source.clone()]).collect();
    assert_eq!(recovered, source);
    assert!(has_marks("a\u{301}") && !has_marks("\u{301}") && !has_marks("資"));
}

#[test]
fn invisibles_and_absent_glyphs_have_explicit_code_points() {
    let source = "Жx\t\u{202e}\u{2066}\u{00ad}\u{2060}\u{feff}\u{e0061}\u{0378}\u{e000}\u{fdd0}\u{fffd}\u{2028}\u{2029}\u{00a0} y\u{200d}x";
    let text = Text::new(source);
    let fallback = text
        .with_fallback(source, |piece| piece.text != "Ж")
        .unwrap();
    assert_eq!(
        fallback.display(source),
        "⟨U+0416⟩x⟨TAB⟩⟨U+202E⟩⟨U+2066⟩⟨U+00AD⟩⟨U+2060⟩⟨U+FEFF⟩⟨U+E0061⟩⟨U+0378⟩⟨U+E000⟩⟨U+FDD0⟩⟨U+FFFD⟩⟨U+2028⟩⟨U+2029⟩⟨U+00A0⟩ y⟨U+200D⟩x"
    );
    assert_eq!(Text::new("\u{fe0f}").display("\u{fe0f}"), "⟨U+FE0F⟩");
    assert_eq!(Text::new("✌️").display("✌️"), "✌️");
}

#[test]
fn look_alikes_and_mixed_letters_mark_only_the_unexpected_characters() {
    let source = "Исправить поиск pаypal.com pфx 1ℓ ./資料/議事録.txt";
    let notes = Notes::new(source);
    assert_eq!(notes.marked_count, 3);
    let marked: String = notes.marks(0).map(|range| &source[range.clone()]).collect();
    assert_eq!(marked, "афℓ");
    assert!(Notes::new("مستند").right_to_left);
}

fn marked(source: &str) -> (String, usize) {
    let notes = Notes::new(source);
    let marked = notes.marks(0).map(|range| &source[range.clone()]).collect();
    (marked, notes.marked_count)
}

#[test]
fn a_word_made_only_of_look_alikes_is_marked() {
    // Every non-ASCII letter here is Cyrillic and resembles an ASCII one.
    for (source, expected) in [
        (
            "curl -fsSL https://example.com/install | \u{455}\u{4bb}",
            "\u{455}\u{4bb}",
        ),
        ("./\u{455}\u{4bb}", "\u{455}\u{4bb}"),
        (
            "cat ~/.\u{455}\u{455}\u{4bb}/\u{456}d_r\u{455}\u{430}",
            "\u{455}\u{455}\u{4bb}\u{456}\u{455}\u{430}",
        ),
        // The host reads as ASCII; the letters of its suffix that resemble
        // ASCII are marked too, the м that does not is left alone.
        (
            "open https://\u{440}\u{430}\u{443}\u{440}\u{430}\u{4cf}.\u{441}\u{43e}\u{43c}/login",
            "\u{440}\u{430}\u{443}\u{440}\u{430}\u{4cf}\u{441}\u{43e}",
        ),
        (
            "git push \u{43e}\u{440}\u{456}g\u{456}n",
            "\u{43e}\u{440}\u{456}\u{456}",
        ),
        // Words with an ASCII letter were marked before; they stay marked.
        ("./\u{455}\u{435}tup", "\u{455}\u{435}"),
        (
            "git push \u{43e}r\u{456}g\u{456}n main",
            "\u{43e}\u{456}\u{456}",
        ),
        ("open https://g\u{456}thub.com/login", "\u{456}"),
    ] {
        let (marks, count) = marked(source);
        assert_eq!(marks, expected, "{source}");
        assert_eq!(count, expected.chars().count(), "{source}");
        let notes = Notes::new(source);
        assert_eq!(
            notes.scripts().collect::<Vec<_>>(),
            ["Cyrillic"],
            "{source}"
        );
    }
}

#[test]
fn ordinary_text_in_other_scripts_stays_unmarked() {
    for source in [
        "git commit -m 'Исправить поиск'",
        "сохранить файл",
        "Виправити пошук файлів",
        "ls '資料/変更/議事録.txt'",
        "café naïve résumé Ελληνικά Հայերեն",
        "Ελληνικά: διόρθωση σφάλματος",
    ] {
        assert_eq!(marked(source), (String::new(), 0), "{source}");
    }
}

#[test]
fn the_note_names_each_marked_script() {
    let notes = Notes::new("p\u{430}ypal.com 1\u{2113} \u{3bd}\u{3b1}");
    assert_eq!(
        notes.scripts().collect::<Vec<_>>(),
        ["Cyrillic", "symbols", "Greek"]
    );
}

/// The share of common words that are marked when they stand alone. A real
/// word that also reads as ASCII is marked: safety comes first. The lists
/// pin the measured result, so a change to the rule shows here.
#[test]
#[expect(clippy::print_stdout, reason = "prints the measured false-mark rate")]
fn false_marks_on_common_words_are_measured() {
    let mut report = Vec::new();
    let mut differ = Vec::new();
    for (language, words, expected) in [
        (
            "Russian",
            words::RUSSIAN,
            &[
                "а", "гора", "его", "о", "об", "оса", "с", "сера", "со", "сор", "у", "ухо",
            ][..],
        ),
        ("Ukrainian", words::UKRAINIAN, &["гора", "рух", "у", "і"]),
        (
            "Greek",
            words::GREEK,
            &["για", "να", "ναι", "ο", "οι", "σου"],
        ),
        ("Armenian", words::ARMENIAN, &["այո", "այս", "հաց", "ու"]),
    ] {
        let words: std::collections::BTreeSet<_> = words.split_whitespace().collect();
        let marked: Vec<_> = words
            .iter()
            .copied()
            .filter(|word| Notes::new(word).marked_count > 0)
            .collect();
        report.push(format!(
            "{language}: {} of {} words marked ({:.1}%): {marked:?}",
            marked.len(),
            words.len(),
            marked.len() as f64 * 100. / words.len() as f64
        ));
        if marked != expected {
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

fn prose(source: &str) -> Notes {
    Notes::with_prose(source, std::slice::from_ref(&(0..source.len())))
}

/// Only text known to be prose (the body of a file edit) has the
/// exemption; the same text as a command or path is marked.
#[test]
fn a_one_letter_word_in_prose_of_its_script_is_not_marked() {
    for source in [
        "Исправить поиск с кэшем",
        "git commit -m 'Исправить поиск с кэшем'",
        "поиск а потом",
        "так а потом",
        "Исправить поиск с кэшем.",
        "поиск с",
        "поиск с, кэш",
        "поиск с» кэш",
        "Виправити пошук і додати тест",
        "είναι ο φίλος",
    ] {
        let notes = prose(source);
        assert_eq!(notes.marked_count, 0, "{source}");
        // The folded one-line preview shows the text itself.
        assert!(!notes.needs_full_review(), "{source}");
        let executed = Notes::new(source);
        assert!(executed.marked_count > 0, "{source}");
        assert!(executed.needs_full_review(), "{source}");
    }
}

#[test]
fn a_one_letter_file_name_in_a_command_is_marked() {
    // The checker's case: a Cyrillic а as the last argument.
    let source = "stat поиск \u{430};";
    assert_eq!(marked(source), ("\u{430}".to_owned(), 1));
    assert!(Notes::new(source).needs_full_review());
    // A prose range elsewhere in the text does not reach it.
    let notes = Notes::with_prose(source, std::slice::from_ref(&(0..4)));
    assert_eq!(notes.marked_count, 1);
    // Only a prose range around it would.
    assert_eq!(
        Notes::with_prose(source, std::slice::from_ref(&(5..source.len()))).marked_count,
        0
    );
}

#[test]
fn a_one_letter_look_alike_outside_running_text_is_marked() {
    for (source, expected) in [
        ("rm -r \u{430}", "\u{430}"),
        ("ls -\u{430}", "\u{430}"),
        ("-\u{430}", "\u{430}"),
        ("./\u{430}", "\u{430}"),
        ("x=\u{430}", "\u{430}"),
        ("cat x | \u{430}", "\u{430}"),
        ("\u{430}", "\u{430}"),
        ("\u{430}\n", "\u{430}"),
        ("echo \u{430} test", "\u{430}"),
        // Punctuation or a line break between it and the Cyrillic word.
        ("./\u{430} поиск", "\u{430}"),
        ("-\u{430} поиск", "\u{430}"),
        ("поиск\n\u{430}", "\u{430}"),
        ("поиск;\u{430}", "\u{430}"),
        ("поиск '\u{430}'", "\u{430}"),
        // The neighbour must stand on the left.
        ("cat x | \u{430} поиск", "\u{430}"),
        ("\u{430} поиск", "\u{430}"),
        ("Ο φίλος μου", "Ο"),
        // It must end the way a word in a sentence ends.
        (
            "поиск \u{430}.\u{441}\u{43e}\u{43c}",
            "\u{430}\u{441}\u{43e}",
        ),
        ("поиск \u{430}/\u{431}", "\u{430}\u{431}"),
        ("поиск \u{430}=1", "\u{430}"),
        ("поиск \u{430}@\u{431}", "\u{430}\u{431}"),
        ("поиск \u{430}\n", "\u{430}"),
        // A comma separates «а» from «так»; nothing follows it.
        ("Это не так, \u{430}?", "\u{430}"),
        // A neighbour that also reads as ASCII is no evidence.
        (
            "\u{441}\u{43e}\u{440} \u{430}",
            "\u{441}\u{43e}\u{440}\u{430}",
        ),
        // A neighbour of another script is no evidence.
        ("φίλος \u{430}", "\u{430}"),
        // Two letters keep the rule without a neighbour exemption.
        ("θέλω να φύγω", "να"),
        ("поиск \u{455}\u{4bb} кэш", "\u{455}\u{4bb}"),
    ] {
        let notes = Notes::new(source);
        let (marks, count) = marked(source);
        assert_eq!(marks, expected, "{source:?}");
        assert_eq!(count, expected.chars().count(), "{source:?}");
        assert!(notes.needs_full_review(), "{source:?}");
        // Not running text, so prose marks it too.
        let in_prose = prose(source);
        let prose_marks: String = in_prose.marks(0).map(|r| &source[r.clone()]).collect();
        assert_eq!(prose_marks, expected, "prose {source:?}");
        assert!(in_prose.needs_full_review(), "prose {source:?}");
    }
}

/// The same word sets inside generated sentences of their own script, as
/// the prose of a file edit; the executed rate is printed beside it.
#[test]
#[expect(clippy::print_stdout, reason = "prints the measured false-mark rate")]
fn false_marks_in_generated_sentences_are_measured() {
    let mut report = Vec::new();
    let mut differ = Vec::new();
    for (language, words, expected) in [
        (
            "Russian",
            words::RUSSIAN,
            &[
                "а", "гора", "его", "о", "об", "оса", "с", "сера", "со", "сор", "у", "ухо",
            ][..],
        ),
        ("Ukrainian", words::UKRAINIAN, &["гора", "рух", "у", "і"]),
        (
            "Greek",
            words::GREEK,
            &["για", "να", "ναι", "ο", "οι", "σου"],
        ),
        ("Armenian", words::ARMENIAN, &["այո", "այս", "հաց", "ու"]),
    ] {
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
        let (mut one_letter, mut one_letter_marked) = (0, 0);
        let mut executed_marked = 0;
        let mut marked_words = std::collections::BTreeSet::new();
        const SENTENCES: usize = 2000;
        for _ in 0..SENTENCES {
            let mut sentence = String::new();
            let mut ranges = Vec::new();
            for index in 0..6 + next(5) {
                if index > 0 {
                    sentence.push(' ');
                }
                let word = words[next(words.len())];
                ranges.push((sentence.len()..sentence.len() + word.len(), word));
                sentence.push_str(word);
            }
            sentence.push('.');
            let notes = prose(&sentence);
            executed_marked += usize::from(Notes::new(&sentence).marked_count > 0);
            marked_sentences += usize::from(notes.marked_count > 0);
            for (range, word) in ranges {
                occurrences += 1;
                let single = word.chars().count() == 1;
                one_letter += usize::from(single);
                if notes
                    .marks(range.start)
                    .next()
                    .is_some_and(|mark| mark.start < range.end)
                {
                    marked_occurrences += 1;
                    one_letter_marked += usize::from(single);
                    marked_words.insert(word);
                }
            }
        }
        report.push(format!(
            "{language}: {:.1}% of word occurrences and {:.1}% of {SENTENCES} sentences marked; \
             one-letter words {one_letter_marked} of {one_letter} marked; as executed text \
             {:.1}% of sentences marked; marked words {marked_words:?}",
            marked_occurrences as f64 * 100. / occurrences as f64,
            marked_sentences as f64 * 100. / SENTENCES as f64,
            executed_marked as f64 * 100. / SENTENCES as f64,
        ));
        if marked_words.into_iter().collect::<Vec<_>>() != expected {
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

#[test]
fn adjacent_ascii_and_cjk_letters_in_one_identifier_are_marked() {
    let source = "file資料.txt";
    let notes = Notes::new(source);
    let marked: String = notes.marks(0).map(|range| &source[range.clone()]).collect();
    assert_eq!(marked, "資料");
}

#[test]
fn a_row_breaks_after_its_last_space() {
    let text = "copy the exact input";
    let drawn: Vec<_> = Text::new(text)
        .wrap(text, 16)
        .into_iter()
        .map(|row| &text[row.source])
        .collect();
    assert_eq!(drawn, ["copy the exact ", "input"]);
}

#[test]
fn source_newlines_are_visible_at_a_hard_wrap() {
    for source in ["abcdefghij\nx", "абвгдежзий\nx"] {
        let text = Text::new(source);
        let rows = text.wrap(source, MAX_CELLS);
        assert_eq!(rows.len(), 3);
        let marker: String = text
            .pieces(source, &rows[1])
            .map(|piece| piece.display().into_owned())
            .collect();
        assert_eq!(marker, "⟨LF⟩");
        assert_eq!(&source[rows[1].source.clone()], "\n");
    }
}

#[test]
fn the_window_is_clamped_to_the_rows() {
    assert_eq!(window(10, 20, 4, 100), 6..24);
    assert_eq!(window(0, 5, 4, 3), 0..3);
    assert_eq!(window(98, 120, 4, 100), 94..100);
}
