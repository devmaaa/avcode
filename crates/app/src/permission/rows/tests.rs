use super::*;

mod readability;
mod symbols;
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
    // `q́` has no precomposed form, so it is in form C and drawn whole.
    let source = "q\u{301} 한 資 👩🏽 α Ж";
    let text = Text::new(source);
    let rows = text.wrap(source, 40);
    let pieces: Vec<_> = text
        .pieces(source, &rows[0])
        .map(|piece| (piece.text, piece.cells))
        .collect();
    for expected in [
        ("q\u{301}", 1),
        ("한", 2),
        ("資", 2),
        ("👩🏽", 2),
        ("α", 1),
        ("Ж", 1),
    ] {
        assert!(pieces.contains(&expected), "{pieces:?}");
    }
    assert_eq!(text.display(source), source);
}

#[test]
fn an_unreadable_stack_of_marks_is_drawn_as_code_points() {
    // In form C: `a` takes no precomposed letter with U+030B, which blocks
    // the marks after it, and `q́` has none.
    let source = "a\u{316}\u{30b}\u{301} q\u{301}";
    let text = Text::new(source);
    // The face decides; here it refuses every stack of marks.
    let fallback = text
        .with_fallback(source, |piece| {
            !has_marks(piece.text) || piece.text.len() < 4
        })
        .unwrap();
    assert_eq!(
        fallback.display(source),
        "⟨U+0061⟩⟨U+0316⟩⟨U+030B⟩⟨U+0301⟩ q\u{301}"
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
    // Every default-ignorable code point is a marker, even in an emoji.
    assert_eq!(Text::new("✌️").display("✌️"), "✌⟨U+FE0F⟩");
    assert_eq!(Text::new("👩🏽‍💻").display("👩🏽‍💻"), "👩🏽⟨U+200D⟩💻");
}

#[test]
fn what_shaping_hides_is_spelled_out() {
    for (source, drawn) in [
        // Precomposed against decomposed: only form C draws as letters.
        ("r\u{e9}sum\u{e9}", "r\u{e9}sum\u{e9}"),
        // A decomposed letter alone draws composed, marked, with its own
        // note line; spelled only beside its composed form.
        ("re\u{301}sume\u{301}", "re\u{301}sume\u{301}"),
        ("r\u{e9}sume\u{301}", "r\u{e9}sum⟨U+0065⟩⟨U+0301⟩"),
        // A singleton (Angstrom sign) alone: drawn, marked, its own note.
        ("\u{212b}", "\u{212b}"),
        // Ignorables are markers, even a variation selector after a letter.
        ("one\u{fe0e} place", "one⟨U+FE0E⟩ place"),
        // Leading and trailing white space is named; inner spaces stay.
        (" one place\u{3000}", "⟨U+0020⟩one place⟨U+3000⟩"),
        ("\t \n", "⟨TAB⟩⟨U+0020⟩⟨LF⟩"),
    ] {
        let spell = ambiguous([&Notes::new(source)]);
        assert_eq!(
            Text::spelling(source, &spell).display(source),
            drawn.replace("⟨LF⟩", "⟨LF⟩\n"),
            "{source:?}"
        );
    }
    // Decomposed letters are counted for their own note line, not as
    // look-alikes, and are underlined.
    let notes = Notes::new("re\u{301}sume\u{301}");
    assert_eq!((notes.marked_count, notes.uncomposed), (0, 2));
    assert_eq!(notes.kinds().count(), 0);
    assert_eq!(notes.marks(0).count(), 2);
    assert!(notes.needs_full_review());
    let line = crate::permission::value::ValueLine::of("re\u{301}sume\u{301}");
    assert_eq!(
        line.marked().notes()[0].1.text(),
        "2 letters are not stored in composed form (Unicode NFC); they are underlined."
    );
    assert_eq!(Notes::new("r\u{e9}sum\u{e9}").marked_count, 0);
}

#[test]
fn a_look_alike_under_a_diacritic_is_marked_anywhere() {
    // The checker's pairs: Cyrillic `ӧ` (over `о`) against Latin `ö`, beside
    // another script and alone in a path.
    assert_eq!(marked("\u{65b0}\u{4e7}"), ("\u{4e7}".to_owned(), 1));
    assert_eq!(marked("\u{65b0}\u{f6}"), (String::new(), 0));
    assert_eq!(marked("Project/\u{4e7}"), ("\u{4e7}".to_owned(), 1));
    assert_eq!(marked("Project/\u{f6}"), (String::new(), 0));
    // The word rule reads base letters under their accents, in any script:
    // Russian `её` reads as `ee`, Greek `όσο` as `ooo`; `όχι` keeps its
    // `χ`, which has no ASCII look-alike, so it is not marked.
    assert_eq!(marked("её").1, 2);
    assert_eq!(marked("όσο").1, 3);
    assert_eq!(marked("όχι").1, 0);
    // A Latin accent sits on an ASCII base: what it looks like.
    assert_eq!(marked("café naïve").1, 0);
    // A Hangul syllable decomposes into jamo, not accents: `아이` is not
    // read as `ᄋ` (which looks like `o`) twice.
    assert_eq!(marked("아이 안녕하세요 우유").1, 0);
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
        // Each marks a resemblance, not a script: the note names every
        // marked code point and what it looks like, and no script.
        let notes = Notes::new(source);
        assert_eq!(notes.script_marks, 0, "{source}");
        assert_eq!(
            notes.kinds().count(),
            notes.look_alikes().count(),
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
    // A letter marked only for its script is named by its script, apart
    // from the look-alikes (S1).
    let han = Notes::new("x\u{65b0}");
    assert_eq!((han.marked_count, han.script_marks), (1, 1));
    assert_eq!(han.kinds().collect::<Vec<_>>(), ["Han"]);
    let notes = Notes::new("p\u{430}ypal.com 1\u{2113} \u{3bd}\u{3b1}");
    assert_eq!(notes.script_marks, 0);
    assert_eq!(
        notes.kinds().collect::<Vec<_>>(),
        [
            "“а” (U+0430) looks like “a”",
            "“ℓ” (U+2113) looks like “l”",
            "“ν” (U+03BD) looks like “v”",
            "“α” (U+03B1) looks like “a”",
        ]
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
                "а", "гора", "его", "её", "о", "об", "оса", "с", "сера", "со", "сор", "у", "ухо",
            ][..],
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

/// No text has an exemption: a one-letter word that reads as ASCII is
/// marked even inside running text of its own script, in a command or in
/// the body of an edit alike.
#[test]
fn a_one_letter_look_alike_word_is_marked_in_any_text() {
    for (source, expected) in [
        ("Исправить поиск с кэшем", "с"),
        ("git commit -m 'Исправить поиск с кэшем'", "с"),
        ("поиск а потом", "а"),
        ("так а потом", "а"),
        ("Исправить поиск с кэшем.", "с"),
        ("поиск с, кэш", "с"),
        ("Виправити пошук і додати тест", "і"),
        ("είναι ο φίλος", "ο"),
    ] {
        let notes = Notes::new(source);
        assert_eq!(marked(source), (expected.to_owned(), 1), "{source}");
        // The folded one-line preview sends the reader to the full input.
        assert!(notes.needs_full_review(), "{source}");
    }
}

#[test]
fn a_one_letter_file_name_in_a_command_is_marked() {
    // The checker's case: a Cyrillic а as the last argument.
    let source = "stat поиск \u{430};";
    assert_eq!(marked(source), ("\u{430}".to_owned(), 1));
    assert!(Notes::new(source).needs_full_review());
}

#[test]
fn a_look_alike_word_beside_anything_is_marked() {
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
    }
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

#[test]
fn a_look_alike_in_a_token_of_several_scripts_is_marked() {
    for (source, expected) in [
        // The checker's path: a Han letter, then a Cyrillic а.
        ("cat /tmp/\u{65b0}\u{430}", "\u{430}"),
        ("cat /tmp/\u{65b0}\u{430}\u{436}", "\u{430}"),
        ("\u{3b1}\u{436}", "\u{3b1}"),
        // One script, or scripts that are written together: unmarked.
        ("cat /tmp/\u{65b0}\u{436}", ""),
        ("ls 議事録のコピー.txt", ""),
        ("ls 한국어漢字", ""),
        ("слово·слово", ""),
        ("ls 新1", ""),
    ] {
        assert_eq!(marked(source).0, expected, "{source:?}");
    }
}
