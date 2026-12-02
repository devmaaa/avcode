use super::*;

#[test]
fn row_ranges_reconstruct_every_original_byte() {
    let adversarial = [
        "x".repeat(1 << 20),
        "    ".repeat(1 << 18),
        " абв     \n\n\t🦀\u{301}\u{200d}\u{202e}\r\n end  \n".to_owned(),
        "a\u{301}".repeat(4096),
        "b".to_owned() + &"\u{301}".repeat(4096),
        "⟨TAB⟩ \u{202e}עברית بالعربية \u{10ffff}\0\u{2800}\u{feff}".repeat(350),
        (0..=0x10ffff)
            .step_by(11)
            .filter_map(char::from_u32)
            .collect(),
    ];
    for source in &adversarial {
        let text = Text::new(source);
        for plan in std::iter::once(&text).chain(
            text.with_fallback(source, |piece| !piece.text.contains('🦀'))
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
