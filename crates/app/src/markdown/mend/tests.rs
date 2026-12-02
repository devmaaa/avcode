use super::mend;

fn mended(text: &str) -> String {
    mend(text).text
}

#[test]
fn open_constructs_draw_without_markers_that_would_vanish() {
    for (received, drawn) in [
        ("hello **wor", "hello wor"),
        ("hello **world**", "hello **world**"),
        ("an _open", "an open"),
        ("~~strike", "strike"),
        ("2 * 3 and snake_case", "2 * 3 and snake_case"),
        ("a `co", "a co"),
        ("a `x*y [z]", "a x\\*y \\[z\\]"),
        ("closed `x` and `open *y", "closed `x` and open \\*y"),
        ("see [the docs](https://example.inv", "see the docs"),
        ("see [the docs", "see the docs"),
        ("see [the docs]", "see the docs"),
        ("see ![a picture](https://example.inv", "see "),
        ("[x] done and [1] cited", "[x] done and [1] cited"),
        ("a &amp; b", "a \\&amp; b"),
        // A tag is text: cut in the middle it is drawn as written so far.
        ("a <scr", "a \\<scr"),
        ("a <script>al", "a \\<script\\>al"),
        ("ends with \\", "ends with "),
    ] {
        assert_eq!(mended(received), drawn, "{received:?}");
    }
}

#[test]
fn lines_that_may_still_become_markup_wait_for_their_first_word() {
    for (received, drawn) in [
        ("para\n-", "para\n"),
        ("para\n- x", "para\n- x"),
        ("- ", ""),
        ("1.", ""),
        ("##", ""),
        ("> ", "> "),
        ("para\n---", "para\n"),
        ("| a | b |", ""),
        ("| a | b |\n", ""),
        ("| a | b |\n|---|", ""),
        ("| a | b |\n|---|---|\n", "| a | b |\n|---|---|\n"),
        ("| a | b |\n|---|---|\n| 1 |", "| a | b |\n|---|---|\n"),
        ("| a | b |\n|---|---|\n| one", "| a | b |\n|---|---|\n| one"),
        ("$$", ""),
    ] {
        assert_eq!(mended(received), drawn, "{received:?}");
    }
}

#[test]
fn an_open_fence_draws_its_code_and_holds_a_line_that_may_close_it() {
    for (received, drawn) in [
        ("```ru", ""),
        ("```rust", ""),
        ("```rust\n", "```rust\n"),
        ("```rust\nfn main", "```rust\nfn main"),
        ("```rust\nlet a = **b `c\n``", "```rust\nlet a = **b `c\n"),
        ("```rust\nx\n```", "```rust\nx\n"),
        ("```rust\nx\n```\n", "```rust\nx\n```\n"),
        ("~~~\n~~", "~~~\n"),
        ("- item\n  ```sh\n  ls\n  `", "- item\n  ```sh\n  ls\n"),
        ("```\ntrailing \\", "```\ntrailing \\"),
    ] {
        assert_eq!(mended(received), drawn, "{received:?}");
    }
}

#[test]
fn a_mended_text_has_nothing_left_open() {
    for received in [
        "| <i>x</i> | &copy; |\n|---|---|\n",
        "hello **wor",
        "a `x*y [z]",
        "see [the docs](https://example.inv",
        "| a | b |\n|---|---|\n| 1 |",
        "- **a\n- *b",
        "***a**",
        "> quote with [link",
    ] {
        let once = mended(received);
        assert_eq!(mended(&once), once, "{received:?}");
    }
}
